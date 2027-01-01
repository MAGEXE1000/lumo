//! A piece of glass: backdrop, tint, rim, shadow and content that all follow one shape.
//!
//! The shape is five numbers in one property set. Springs run on those numbers inside the
//! compositor, and everything else is an expression of them, so no part can lag behind another.
use crate::effect::Effect;
use crate::gfx::Gfx;
use lumo_motion::{Animated, Spring};
use lumo_shapes::color::{Color, Palette};
use lumo_shapes::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Foundation::{IReference, PropertyValue, TimeSpan};
use windows::Graphics::Effects::IGraphicsEffectSource;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

pub fn ui_color(c: Color) -> windows::UI::Color {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    windows::UI::Color { A: q(c.a), R: q(c.r), G: q(c.g), B: q(c.b) }
}
pub fn single(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}
pub fn span(d: Duration) -> TimeSpan {
    TimeSpan { Duration: (d.as_nanos() / 100) as i64 }
}

/// Recommended relaxed wallpaper blur radius (at 1/8 screen resolution) so blurred wallpaper glass
/// stays calm and soft without heavy, dizzying backdrop swimming.
pub const WALLPAPER_BLUR_RADIUS: usize = 4;

/// How the glass is made; shared by all pieces on one screen.
#[derive(Clone)]
pub enum Backdrop {
    /// What is behind the window, blurred live by the compositor.
    Live,
    /// The wallpaper, blurred once. Placed at the origin of the overlay.
    Wallpaper(CompositionBrush),
    Solid,
}

pub struct GlassStyle {
    pub backdrop: Backdrop,
    pub shadow: CompositionNineGridBrush,
    pub shadow_reach: f32,
}

impl GlassStyle {
    pub fn new(gfx: &Rc<Gfx>, backdrop: Backdrop, scale: f32, strength: f32) -> Result<GlassStyle> {
        let (reach, corner) = ((30.0 * scale).round(), (22.0 * scale).round());
        let inset = reach + corner;
        let n = (inset * 2.0) as u32 + 2;
        let px = shadow_pixels(n, reach, corner, strength);
        let layer = gfx.layer()?;
        layer.paint(n as f32, n as f32, 1.0, |p| p.raw(n, n, &px))?;
        layer.stretch()?;
        let nine = gfx.compositor.CreateNineGridBrush()?;
        nine.SetInsets(inset)?;
        nine.SetSource(layer.brush())?;
        Ok(GlassStyle { backdrop, shadow: nine, shadow_reach: reach })
    }
    /// Reuse an already-built shadow brush when only colours or backdrop changed (zero CPU stall).
    pub fn with_shadow(backdrop: Backdrop, shadow: CompositionNineGridBrush, shadow_reach: f32) -> GlassStyle {
        GlassStyle { backdrop, shadow, shadow_reach }
    }
}

fn shadow_pixels(n: u32, reach: f32, corner: f32, strength: f32) -> Vec<u8> {
    let half = n as f32 / 2.0;
    let edge = half - reach;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (px, py) = ((x as f32 + 0.5 - half).abs(), (y as f32 + 0.5 - half).abs());
            let (qx, qy) = (px - edge + corner, py - edge + corner);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner;
            // A wide soft fall-off plus a tight contact shadow.
            let soft = (1.0 - (d / reach + 0.12).clamp(0.0, 1.0)).powi(3) * 0.62;
            let tight = (1.0 - (d / (reach * 0.22)).clamp(0.0, 1.0)).powi(2) * 0.30;
            let a = ((soft + tight) * strength).clamp(0.0, 1.0);
            out.extend_from_slice(&[0, 0, 0, (a * 255.0).round() as u8]);
        }
    }
    out
}

/// Where a piece of glass is, in physical pixels of its overlay. `ax`/`ay` say which point of it
/// stays put while it grows: `(0.5, 1.0)` is the middle of the bottom edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub rect: Rect,
    pub radius: f32,
}

pub struct Glass {
    gfx: Rc<Gfx>,
    pub root: ContainerVisual,
    props: CompositionPropertySet,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    shadow: SpriteVisual,
    rim: ShapeVisual,
    /// Clipped to the shape; its origin is the overlay's origin.
    pub content: ContainerVisual,
    /// Not clipped; its origin is the overlay's origin too.
    pub above: ContainerVisual,
    anchor: Cell<(f32, f32)>,
    values: RefCell<[Animated; 5]>,
    visible: Cell<bool>,
    pressed: Cell<bool>,
    lifted: Cell<(f32, f32)>,
    /// Persistent vertical elevation offset (e.g. `-5 DIP` raised 2FA/OTP main pill) kept
    /// independent of hover `lifted` so hovering/unhovering never flattens the active float.
    elevation: Cell<f32>,
    fade_until: Cell<Option<Instant>>,
    /// Remembered origin shape from `morph_from`, so `menu_close` smoothly reverse-morphs back into it.
    origin: Cell<Option<Shape>>,
    /// Blurs what other glass of the same window shows underneath.
    frost: RefCell<Option<SpriteVisual>>,
}

const NAMES: [&HSTRING; 5] = [h!("px"), h!("py"), h!("w"), h!("h"), h!("r")];

impl Glass {
    pub fn new(gfx: &Rc<Gfx>, overlay: (f32, f32)) -> Result<Glass> {
        let c = &gfx.compositor;
        let props = c.CreatePropertySet()?;
        for n in NAMES.iter().chain(&[h!("ax"), h!("ay")]) {
            props.InsertScalar(n, 0.0)?;
        }
        let expr = |e: &HSTRING| -> Result<ExpressionAnimation> {
            let x = c.CreateExpressionAnimationWithExpression(e)?;
            x.SetReferenceParameter(h!("g"), &props)?;
            Ok(x)
        };
        const POS: &str = "Vector2(g.px - g.w * g.ax, g.py - g.h * g.ay)";
        let pos2 = expr(&HSTRING::from(POS))?;
        let pos3 = expr(&HSTRING::from("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?;
        let size = expr(h!("Vector2(g.w, g.h)"))?;
        let radius = expr(h!("Vector2(Min(g.r, g.h / 2), Min(g.r, g.h / 2))"))?;

        let geo = c.CreateRoundedRectangleGeometry()?;
        geo.StartAnimation(h!("Offset"), &pos2)?;
        geo.StartAnimation(h!("Size"), &size)?;
        geo.StartAnimation(h!("CornerRadius"), &radius)?;

        let root = c.CreateContainerVisual()?;
        let shadow = c.CreateSpriteVisual()?;
        let body = c.CreateContainerVisual()?;
        body.SetSize(Vector2 { X: overlay.0, Y: overlay.1 })?;
        body.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;
        let (backdrop, tint) = (c.CreateSpriteVisual()?, c.CreateSpriteVisual()?);
        for v in [&backdrop, &tint] {
            v.StartAnimation(h!("Offset"), &pos3)?;
            v.StartAnimation(h!("Size"), &size)?;
            body.Children()?.InsertAtTop(v)?;
        }
        let content = c.CreateContainerVisual()?;
        body.Children()?.InsertAtTop(&content)?;
        let above = c.CreateContainerVisual()?;

        let rim = c.CreateShapeVisual()?;
        rim.SetSize(Vector2 { X: overlay.0, Y: overlay.1 })?;
        let line = c.CreateRoundedRectangleGeometry()?;
        line.StartAnimation(h!("Offset"), &expr(h!("Vector2(g.px - g.w * g.ax + 0.5, g.py - g.h * g.ay + 0.5)"))?)?;
        line.StartAnimation(h!("Size"), &expr(h!("Vector2(Max(g.w - 1, 0), Max(g.h - 1, 0))"))?)?;
        line.StartAnimation(h!("CornerRadius"), &expr(h!("Vector2(Max(Min(g.r, g.h / 2) - 0.5, 0), Max(Min(g.r, g.h / 2) - 0.5, 0))"))?)?;
        let shape = c.CreateSpriteShapeWithGeometry(&line)?;
        shape.SetStrokeThickness(1.0)?;
        rim.Shapes()?.Append(&shape)?;

        let kids = root.Children()?;
        kids.InsertAtTop(&shadow)?;
        kids.InsertAtTop(&body)?;
        kids.InsertAtTop(&rim)?;
        kids.InsertAtTop(&above)?;
        root.SetIsVisible(false)?;
        Ok(Glass {
            gfx: gfx.clone(),
            root,
            props,
            backdrop,
            tint,
            shadow,
            rim,
            content,
            above,
            anchor: Cell::new((0.0, 0.0)),
            values: RefCell::new([Animated::new(0.0); 5]),
            visible: Cell::new(false),
            pressed: Cell::new(false),
            lifted: Cell::new((0.0, 1.0)),
            elevation: Cell::new(0.0),
            fade_until: Cell::new(None),
            origin: Cell::new(None),
            frost: RefCell::new(None),
        })
    }

    /// For glass that lies on other glass. The live backdrop only knows what is behind the window, so
    /// without this the text underneath would shine through. Call it before `style`.
    pub fn over(&self) -> Result<()> {
        let v = self.gfx.compositor.CreateSpriteVisual()?;
        v.StartAnimation(h!("Offset"), &self.expr(h!("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?)?;
        v.StartAnimation(h!("Size"), &self.expr(h!("Vector2(g.w, g.h)"))?)?;
        self.backdrop.Parent()?.Children()?.InsertAbove(&v, &self.backdrop)?;
        self.frost.replace(Some(v));
        Ok(())
    }
    /// A formula in which `g` is the shape.
    fn expr(&self, e: &HSTRING) -> Result<ExpressionAnimation> {
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(e)?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        Ok(x)
    }

    pub fn style(&self, s: &GlassStyle, p: &Palette) -> Result<()> {
        let c = &self.gfx.compositor;
        match &s.backdrop {
            Backdrop::Live => {
                if let Ok(behind) = c.CreateHostBackdropBrush() {
                    // Keep backdrop saturation calm and natural so opening/closing panels never looks dizzying.
                    let src = CompositionEffectSourceParameter::Create(h!("behind"))?;
                    let fx = Effect::saturation(src.cast::<IGraphicsEffectSource>()?, if p.dark { 1.12 } else { 1.08 });
                    let brush = c.CreateEffectFactory(&fx)?.CreateBrush()?;
                    brush.SetSourceParameter(h!("behind"), &behind)?;
                    self.backdrop.SetBrush(&brush)?;
                } else {
                    self.backdrop.SetBrush(&c.CreateColorBrushWithColor(ui_color(p.solid))?)?;
                }
            }
            Backdrop::Wallpaper(b) => self.backdrop.SetBrush(b)?,
            Backdrop::Solid => {
                // Pure flat matte obsidian / porcelain surface — zero glossy gradient or cheap haze.
                self.backdrop.SetBrush(&c.CreateColorBrushWithColor(ui_color(p.solid))?)?;
            }
        }
        if let Some(f) = &*self.frost.borrow() {
            let live = matches!(s.backdrop, Backdrop::Live);
            if live {
                let src = CompositionEffectSourceParameter::Create(h!("below"))?;
                let sigma = crate::effect::relaxed_sigma(s.shadow_reach / 30.0);
                let brush = c.CreateEffectFactory(&Effect::blur(src.cast::<IGraphicsEffectSource>()?, sigma))?.CreateBrush()?;
                brush.SetSourceParameter(h!("below"), &c.CreateBackdropBrush()?)?;
                f.SetBrush(&brush)?;
            }
            f.SetIsVisible(live)?;
        }
        // The wallpaper is drawn as if the sprite were the whole screen.
        let expr = |e: &HSTRING| self.expr(e);
        if let Backdrop::Wallpaper(_) = s.backdrop {
            self.backdrop.StopAnimation(h!("Offset"))?;
            self.backdrop.StopAnimation(h!("Size"))?;
            self.backdrop.SetOffset(Vector3::default())?;
            self.backdrop.SetSize(self.rim.Size()?)?;
        } else {
            self.backdrop.StartAnimation(h!("Offset"), &expr(h!("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?)?;
            self.backdrop.StartAnimation(h!("Size"), &expr(h!("Vector2(g.w, g.h)"))?)?;
        }
        if matches!(s.backdrop, Backdrop::Solid) {
            self.tint.SetIsVisible(false)?;
            self.tint.SetBrush(None)?;
        } else {
            self.tint.SetIsVisible(true)?;
            // Gently steady live-blur transparency so background movement never feels distracting.
            let boost = if matches!(s.backdrop, Backdrop::Live) { 0.05 } else { 0.0 };
            let t0 = p.tint.0.alpha((p.tint.0.a + boost).min(0.95));
            let t1 = p.tint.1.alpha((p.tint.1.a + boost).min(0.97));
            let tint = c.CreateLinearGradientBrush()?;
            tint.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
            tint.SetEndPoint(Vector2 { X: 0.0, Y: 1.0 })?;
            tint.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(t0))?)?;
            tint.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(t1))?)?;
            self.tint.SetBrush(&tint)?;
        }

        // Whisper-thin flat matte border only when requested or in light mode — never glossy/shiny.
        let show_rim = p.outline || !p.dark;
        self.rim.SetIsVisible(show_rim)?;
        if show_rim {
            let stroke = c.CreateColorBrushWithColor(ui_color(p.rim))?;
            self.rim.Shapes()?.GetAt(0)?.cast::<CompositionSpriteShape>()?.SetStrokeBrush(&stroke)?;
        }

        self.shadow.SetBrush(&s.shadow)?;
        let r = s.shadow_reach;
        self.shadow.StartAnimation(h!("Offset"), &expr(&HSTRING::from(format!("Vector3(g.px - g.w * g.ax - {r}, g.py - g.h * g.ay - {r} + {}, 0)", (r * 0.18).round())))?)?;
        self.shadow.StartAnimation(h!("Size"), &expr(&HSTRING::from(format!("Vector2(g.w + {}, g.h + {})", r * 2.0, r * 2.0)))?)
    }

    pub fn resize_overlay(&self, w: f32, h: f32) -> Result<()> {
        let s = Vector2 { X: w, Y: h };
        self.rim.SetSize(s)?;
        self.content.Parent()?.cast::<Visual>()?.SetSize(s)
    }

    /// Tie content of size `w`×`h` to the leading edge of the morphing glass so panels rise
    /// seamlessly out of the bar, bounce together with spring overshoot (no blank top gap), and
    /// stay symmetrically centered horizontally.
    pub fn pin(&self, v: &ContainerVisual, w: f32, h: f32) -> Result<()> {
        v.SetSize(Vector2 { X: w, Y: h })?;
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(format!(
            "Vector3(g.px - g.w * g.ax + (g.w - {w}) * 0.5, g.py - g.h * g.ay + (1 - g.ay) * (g.h - {h}), 0)"
        )))?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        v.StartAnimation(h!("Offset"), &x)
    }

    fn numbers(&self, s: Shape) -> [f32; 5] {
        let (ax, ay) = self.anchor.get();
        [s.rect.x + s.rect.w * ax, s.rect.y + s.rect.h * ay, s.rect.w, s.rect.h, s.radius]
    }

    /// Change the resting point without moving anything.
    pub fn set_anchor(&self, ax: f32, ay: f32) -> Result<()> {
        if self.anchor.get() == (ax, ay) {
            return Ok(());
        }
        let now = Instant::now();
        let shape = self.shape(now);
        self.anchor.set((ax, ay));
        self.props.InsertScalar(h!("ax"), ax)?;
        self.props.InsertScalar(h!("ay"), ay)?;
        self.move_to(shape, None)
    }

    /// Head for a shape. `None` jumps there.
    pub fn move_to(&self, s: Shape, spring: Option<Spring>) -> Result<()> {
        self.move_to_fluid(s, spring, None, true)
    }
    /// Head for a shape, optionally lagging one axis behind the other for a liquid morph.
    pub fn move_to_fluid(&self, s: Shape, primary: Option<Spring>, secondary: Option<Spring>, grow_h_leads: bool) -> Result<()> {
        let now = Instant::now();
        let target = self.numbers(s);
        let mut vals = self.values.borrow_mut();
        for (i, a) in vals.iter_mut().enumerate() {
            let spring = match secondary {
                Some(sec) => match (i, grow_h_leads) {
                    (1 | 3 | 4, true) | (0 | 2 | 4, false) => primary,
                    _ => Some(sec),
                },
                None => primary,
            };
            if a.target() == target[i] && (spring.is_some() || a.settled(now)) {
                continue;
            }
            drive(&self.gfx.compositor, &self.props, NAMES[i], a, target[i], spring, now)?;
        }
        Ok(())
    }
    /// Where it is on screen right now.
    pub fn shape(&self, now: Instant) -> Shape {
        let v = self.values.borrow();
        let [px, py, w, h, r] = [0, 1, 2, 3, 4].map(|i| v[i].value(now));
        let (ax, ay) = self.anchor.get();
        Shape { rect: rect(px - w * ax, py - h * ay, w, h), radius: r }
    }
    pub fn target(&self) -> Shape {
        let v = self.values.borrow();
        let [px, py, w, h, r] = [0, 1, 2, 3, 4].map(|i| v[i].target());
        let (ax, ay) = self.anchor.get();
        Shape { rect: rect(px - w * ax, py - h * ay, w, h), radius: r }
    }
    /// How long until nothing of it is more than a pixel from where it belongs.
    pub fn left(&self, now: Instant) -> Duration {
        self.values.borrow().iter().map(|v| v.left(now, 1.0)).max().unwrap_or_default()
    }
    pub fn settled(&self, now: Instant) -> bool {
        self.values.borrow().iter().all(|v| v.settled(now))
    }
    pub fn visible(&self) -> bool {
        self.visible.get()
    }
    pub fn show(&self) -> Result<()> {
        self.visible.set(true);
        self.lifted.set((0.0, 1.0));
        self.pressed.set(false);
        self.fade_until.set(None);
        self.root.SetIsVisible(true)?;
        put(&self.root, h!("Offset.X"), 0.0)?;
        put(&self.root, h!("Offset.Y"), self.elevation.get())?;
        fade(&self.root, None, 1.0, Duration::ZERO, Duration::ZERO)?;
        scale(&self.root, None, 1.0, None, Duration::ZERO)
    }
    pub fn hide(&self) -> Result<()> {
        self.visible.set(false);
        self.fade_until.set(None);
        self.origin.set(None);
        self.elevation.set(0.0);
        self.root.SetIsVisible(false)
    }
    /// Remembered origin shape from `morph_from`, if any.
    pub fn origin(&self) -> Option<Shape> {
        self.origin.get()
    }
    /// Cancel an in-flight collapse/pop-out and smoothly spring back to full visibility
    /// (e.g. when a second notification arrives mid-collapse), anchored at the exact chosen corner.
    pub fn revive(&self, spring: Option<Spring>, time: Duration) -> Result<()> {
        let was_hidden = !self.visible.get() && self.fade_until.get().is_none();
        self.visible.set(true);
        self.fade_until.set(None);
        self.lifted.set((0.0, 1.0));
        self.pressed.set(false);
        self.root.SetIsVisible(true)?;
        let (ax, ay) = self.anchor.get();
        let r = self.target().rect;
        self.root.SetCenterPoint(Vector3 { X: r.x + r.w * ax, Y: r.y + r.h * ay, Z: 0.0 })?;
        let base_y = self.elevation.get();
        if was_hidden {
            put(&self.root, h!("Offset.X"), 0.0)?;
            put(&self.root, h!("Offset.Y"), base_y)?;
            fade(&self.root, Some(0.0), 1.0, time, Duration::ZERO)?;
            scale(&self.root, Some(0.92), 1.0, spring, Duration::ZERO)
        } else {
            fade(&self.root, None, 1.0, time, Duration::ZERO)?;
            go(&self.root, h!("Offset.X"), None, 0.0, spring, Duration::ZERO)?;
            go(&self.root, h!("Offset.Y"), None, base_y, spring, Duration::ZERO)?;
            scale(&self.root, None, 1.0, spring, Duration::ZERO)
        }
    }
    /// Give way a little under the finger.
    pub fn press(&self, down: bool, on: Option<Spring>) -> Result<()> {
        self.press_fluid(down, on, false)
    }
    /// Give way under the finger, with subtle volume-preserving squash when `venom` is true.
    pub fn press_fluid(&self, down: bool, on: Option<Spring>, venom: bool) -> Result<()> {
        if self.pressed.replace(down) == down {
            return Ok(());
        }
        let r = self.target().rect;
        self.root.SetCenterPoint(Vector3 { X: r.cx(), Y: r.cy(), Z: 0.0 })?;
        if venom && down {
            go(&self.root, h!("Scale.X"), None, 1.012, on, Duration::ZERO)?;
            go(&self.root, h!("Scale.Y"), None, 0.96, on, Duration::ZERO)
        } else {
            scale(&self.root, None, if down { 0.965 } else { 1.0 }, on, Duration::ZERO)
        }
    }
    /// Current persistent vertical elevation offset in physical pixels (independent of hover lift).
    pub fn elevation(&self) -> f32 {
        self.elevation.get()
    }
    /// Set persistent vertical elevation (e.g. `-5.0 * scale` while a 2FA/OTP code is showing on
    /// `Island::Pill`, or `0.0` at rest). Composes cleanly with `hover_lift` (`Offset.Y = elevation + hover_dy`)
    /// so pointer hover/unhover NEVER flattens the active elevation!
    pub fn set_elevation(&self, dy: f32, spring: Option<Spring>) -> Result<()> {
        if (self.elevation.get() - dy).abs() < 0.01 {
            return Ok(());
        }
        self.elevation.set(dy);
        let (hover_dy, _) = self.lifted.get();
        go(&self.root, h!("Offset.Y"), None, dy + hover_dy, spring, Duration::ZERO)
    }
    /// Crisp center-anchored arrival bounce (`Scale 0.94 -> 1.0`) when a 2FA/OTP code arrives on
    /// `Island::Pill`, pairing seamlessly with `set_elevation`.
    pub fn otp_pop(&self, spring: Option<Spring>) -> Result<()> {
        let Some(s) = spring else {
            return scale(&self.root, None, 1.0, None, Duration::ZERO);
        };
        let r = self.target().rect;
        self.root.SetCenterPoint(Vector3 { X: r.cx(), Y: r.cy(), Z: 0.0 })?;
        scale(&self.root, Some(0.94), 1.0, Some(s), Duration::ZERO)
    }
    /// Rise towards the pointer by `dy` pixels; 0 to lie down again.
    pub fn lift(&self, dy: f32, on: Option<Spring>) -> Result<()> {
        self.hover_lift(dy, 1.0, on)
    }
    /// Rise towards the pointer by `dy` pixels with an optional subtle scale bloom.
    pub fn hover_lift(&self, dy: f32, boost_scale: f32, on: Option<Spring>) -> Result<()> {
        let boost_scale = boost_scale.clamp(0.96, 1.04);
        if self.lifted.replace((dy, boost_scale)) == (dy, boost_scale) {
            return Ok(());
        }
        go(&self.root, h!("Offset.Y"), None, self.elevation.get() + dy, on, Duration::ZERO)?;
        if !self.pressed.get() {
            let r = self.target().rect;
            self.root.SetCenterPoint(Vector3 { X: r.cx(), Y: r.cy(), Z: 0.0 })?;
            scale(&self.root, None, boost_scale, on, Duration::ZERO)?;
        }
        Ok(())
    }
    /// The point that stays while the glass grows, for expressions about it.
    pub(crate) fn rest(&self, v: &Visual) -> Result<()> {
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(h!("Vector3(g.px, g.py, 0)"))?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        v.StartAnimation(h!("CenterPoint"), &x)
    }
    pub fn anchor(&self) -> (f32, f32) {
        self.anchor.get()
    }
    /// Fade and scale in from the point nearest its owner.
    pub fn pop_in(&self, from: (f32, f32), time: Duration) -> Result<()> {
        self.show()?;
        if time.is_zero() {
            return Ok(());
        }
        self.root.SetCenterPoint(Vector3 { X: from.0, Y: from.1, Z: 0.0 })?;
        fade(&self.root, Some(0.0), 1.0, time, Duration::ZERO)?;
        zoom(&self.root, Some(0.94), 1.0, time)
    }
    /// Poised Smooth spring pop-in with gentle rise and scale bloom alongside the fade.
    pub fn pop_in_fluid(&self, from: (f32, f32), dy: f32, spring: Option<Spring>, time: Duration) -> Result<()> {
        let Some(s) = spring.filter(|_| !time.is_zero()) else {
            return self.pop_in(from, time);
        };
        self.show()?;
        self.origin.set(None);
        self.root.SetCenterPoint(Vector3 { X: from.0, Y: from.1, Z: 0.0 })?;
        fade(&self.root, Some(0.0), 1.0, time.mul_f32(0.75), Duration::ZERO)?;
        scale(&self.root, Some(0.90), 1.0, Some(s), Duration::ZERO)?;
        go(&self.root, h!("Offset.Y"), Some(dy), 0.0, Some(s), Duration::ZERO)
    }
    /// Bouncy corner-origin notification emergence: pins transform origin to the exact chosen corner
    /// `(r.x + r.w * ax, r.y + r.h * ay)`, starts tucked right into that corner (`Scale = 0.30`,
    /// `Offset = (dx, dy)`), and springs smoothly out into place while snapping opacity solid in the
    /// first ~32% of `fade_time` so the whole bouncy emergence feels crisp and tactile.
    pub fn corner_pop_in(&self, dx: f32, dy: f32, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
        self.show()?;
        let Some(s) = spring.filter(|_| !fade_time.is_zero()) else {
            return Ok(());
        };
        let (ax, ay) = self.anchor.get();
        let r = self.target().rect;
        self.root.SetCenterPoint(Vector3 { X: r.x + r.w * ax, Y: r.y + r.h * ay, Z: 0.0 })?;
        fade(&self.root, Some(0.0), 1.0, fade_time.mul_f32(0.32), Duration::ZERO)?;
        scale(&self.root, Some(0.30), 1.0, Some(s), Duration::ZERO)?;
        if dx != 0.0 {
            go(&self.root, h!("Offset.X"), Some(dx), 0.0, Some(s), Duration::ZERO)?;
        }
        if dy != 0.0 {
            go(&self.root, h!("Offset.Y"), Some(dy), 0.0, Some(s), Duration::ZERO)?;
        }
        Ok(())
    }
    /// Clean zero-bounce reverse of `corner_pop_in`: starts directly from the live animated value
    /// (zero recoil bounce, zero snap if dismissed mid-entry) and slides smoothly straight back INTO
    /// the exact chosen corner (`Scale = 0.36`, `Offset = (dx, dy)`). `tick()` finishes hiding it.
    pub fn corner_collapse_out(&self, dx: f32, dy: f32, time: Duration) -> Result<()> {
        if time.is_zero() || !self.visible() {
            return self.hide();
        }
        self.visible.set(false);
        self.fade_until.set(Some(Instant::now() + time));
        let (ax, ay) = self.anchor.get();
        let r = self.target().rect;
        self.root.SetCenterPoint(Vector3 { X: r.x + r.w * ax, Y: r.y + r.h * ay, Z: 0.0 })?;
        let c = &self.gfx.compositor;
        let exit_ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.36, Y: 0.0 }, Vector2 { X: 0.68, Y: 1.0 })?;
        let run_axis = |prop: &HSTRING, delta: f32| -> Result<()> {
            let a = c.CreateScalarKeyFrameAnimation()?;
            // Omit keyframe 0.0 so Composition smoothly interpolates from the live offset.
            a.InsertKeyFrameWithEasingFunction(1.0, delta, &exit_ease)?;
            a.SetDuration(span(time))?;
            self.root.StartAnimation(prop, &a)
        };
        if dx != 0.0 {
            run_axis(h!("Offset.X"), dx)?;
        }
        if dy != 0.0 {
            run_axis(h!("Offset.Y"), dy)?;
        }
        for prop in SIDES {
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, 0.36, &exit_ease)?;
            a.SetDuration(span(time))?;
            self.root.StartAnimation(prop, &a)?;
        }
        let op = c.CreateScalarKeyFrameAnimation()?;
        op.InsertKeyFrame(0.30, 1.0)?;
        op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &exit_ease)?;
        op.SetDuration(span(time))?;
        self.root.StartAnimation(h!("Opacity"), &op)
    }
    /// Alias forwarding to `corner_pop_in` so existing callers automatically get bouncy corner origin.
    pub fn slide_in_bouncy(&self, dx: f32, dy: f32, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
        self.corner_pop_in(dx, dy, spring, fade_time)
    }
    /// Alias forwarding to `corner_collapse_out` so existing callers automatically get reverse corner collapse.
    pub fn slide_out_bouncy(&self, dx: f32, dy: f32, time: Duration) -> Result<()> {
        self.corner_collapse_out(dx, dy, time)
    }
    /// Start at `from` shape (e.g. a clicked bar pill or menu trigger) and spring-morph directly
    /// into `to` (width, height, position, and corner radius all interpolated by the compositor).
    pub fn morph_from(&self, from: Shape, to: Shape, primary: Option<Spring>, secondary: Option<Spring>, fade_time: Duration) -> Result<()> {
        self.move_to(from, None)?;
        self.show()?;
        self.origin.set(Some(from));
        if !fade_time.is_zero() {
            fade(&self.root, Some(0.0), 1.0, fade_time, Duration::ZERO)?;
        }
        self.move_to_fluid(to, primary, secondary, to.rect.h >= from.rect.h)
    }
    /// Smooth reverse-morph exit back into `target` (the mirror of `morph_from`): holds body
    /// opacity briefly while width, height, position, and corners shrink cleanly into `target`,
    /// then dissolves softly so menus never pop out abruptly. `tick()` hides it on completion.
    pub fn morph_out(&self, target: Shape, primary: Option<Spring>, secondary: Option<Spring>, time: Duration) -> Result<()> {
        if time.is_zero() || !self.visible() {
            return self.hide();
        }
        self.visible.set(false);
        self.fade_until.set(Some(Instant::now() + time));
        let now = Instant::now();
        let cur = self.shape(now);
        let (ax, ay) = self.anchor.get();
        self.root.SetCenterPoint(Vector3 {
            X: target.rect.x + target.rect.w * ax,
            Y: target.rect.y + target.rect.h * ay,
            Z: 0.0,
        })?;
        self.move_to_fluid(target, primary, secondary, target.rect.h < cur.rect.h)?;
        // Hold crisp briefly so the reverse morph visibly tucks back into the anchor before fading out.
        let c = &self.gfx.compositor;
        let out_ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.40, Y: 0.0 }, Vector2 { X: 0.85, Y: 1.0 })?;
        let op = c.CreateScalarKeyFrameAnimation()?;
        op.InsertKeyFrame(0.32, 0.88)?;
        op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &out_ease)?;
        op.SetDuration(span(time))?;
        self.root.StartAnimation(h!("Opacity"), &op)?;
        if let Some(s) = primary {
            scale(&self.root, None, 0.94, Some(s), Duration::ZERO)
        } else {
            zoom(&self.root, None, 0.94, time)
        }
    }
    /// Open a left-click or context menu with a calm-bouncy morph matching `menu_close`:
    /// - If `from` is `Some`, morphs directly out of that anchor pill (remembering it for `menu_close`).
    /// - Otherwise expands softly (`0.90 -> 1.0`) from `anchor_point` with a gentle `dy` glide.
    #[allow(clippy::too_many_arguments)]
    pub fn menu_open(
        &self,
        from: Option<Shape>,
        to: Shape,
        anchor_point: (f32, f32),
        dy: f32,
        primary: Option<Spring>,
        secondary: Option<Spring>,
        time: Duration,
    ) -> Result<()> {
        if let Some(start) = from {
            return self.morph_from(start, to, primary, secondary, time);
        }
        self.move_to(to, None)?;
        self.pop_in_fluid(anchor_point, dy, primary, time)
    }
    /// Close a left-click or right-click menu with a smooth reverse-morph exit:
    /// - If opened via `morph_from`, morphs directly back into its remembered origin pill.
    /// - Otherwise smoothly contracts toward `fallback_anchor` with a subtle `dy` tuck.
    pub fn menu_close(
        &self,
        fallback_anchor: (f32, f32),
        dy: f32,
        primary: Option<Spring>,
        secondary: Option<Spring>,
        time: Duration,
    ) -> Result<()> {
        if time.is_zero() || !self.visible() {
            return self.hide();
        }
        if let Some(from) = self.origin.get() {
            return self.morph_out(from, primary, secondary, time);
        }
        let cur = self.shape(Instant::now());
        let (ax, ay) = self.anchor.get();
        let w = (cur.rect.w * 0.64).clamp(48.0, cur.rect.w.max(48.0));
        let h = (cur.rect.h * 0.42).clamp(24.0, cur.rect.h.max(24.0));
        let x = fallback_anchor.0 - w * ax;
        let y = fallback_anchor.1 - h * ay + dy * 0.4;
        let target = Shape { rect: rect(x, y, w, h), radius: cur.radius.max((h * 0.5).min(22.0)) };
        self.morph_out(target, primary, secondary, time)
    }
    /// Morph an already-visible glass surface smoothly to `to` (e.g. when a second notification
    /// arrives on the same card). If `pulse_scale != 1.0` (e.g. `0.985`), gives a crisp subtle
    /// tactile confirmation even when bounds are unchanged.
    pub fn morph_to(&self, to: Shape, primary: Option<Spring>, secondary: Option<Spring>, pulse_scale: f32) -> Result<()> {
        self.revive(primary, Duration::from_millis(80))?;
        let now = Instant::now();
        let cur = self.shape(now);
        self.move_to_fluid(to, primary, secondary, to.rect.h >= cur.rect.h)?;
        if (pulse_scale - 1.0).abs() > 1e-3 && primary.is_some() {
            let (ax, ay) = self.anchor.get();
            self.root.SetCenterPoint(Vector3 {
                X: to.rect.x + to.rect.w * ax,
                Y: to.rect.y + to.rect.h * ay,
                Z: 0.0,
            })?;
            scale(&self.root, Some(pulse_scale.clamp(0.94, 1.05)), 1.0, primary, Duration::ZERO)?;
        }
        Ok(())
    }
    /// Smoothly spring-collapse the glass shape toward `target` while fading out (used for
    /// bouncy notification dismiss/timeout and panel collapse). `tick()` finishes hiding it.
    pub fn collapse_to(&self, target: Shape, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
        if fade_time.is_zero() || !self.visible() {
            return self.hide();
        }
        self.visible.set(false);
        let until = Instant::now() + fade_time;
        self.fade_until.set(Some(until));
        let (ax, ay) = self.anchor.get();
        let cur = self.target().rect;
        self.root.SetCenterPoint(Vector3 { X: cur.x + cur.w * ax, Y: cur.y + cur.h * ay, Z: 0.0 })?;
        self.move_to(target, spring)?;
        fade(&self.root, None, 0.0, fade_time, Duration::ZERO)?;
        if let Some(s) = spring {
            scale(&self.root, None, 0.92, Some(s), Duration::ZERO)
        } else {
            zoom(&self.root, None, 0.92, fade_time)
        }
    }
    /// Spring a transient mini-pill (recording, screenshot, live activity) smoothly OUT of the
    /// adjacent pill's edge `adjacent_edge` into `target`.
    pub fn emerge_from_pill(&self, adjacent_edge: Shape, target: Shape, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
        self.move_to(adjacent_edge, None)?;
        self.show()?;
        let (ax, ay) = self.anchor.get();
        self.root.SetCenterPoint(Vector3 {
            X: adjacent_edge.rect.x + adjacent_edge.rect.w * ax,
            Y: adjacent_edge.rect.y + adjacent_edge.rect.h * ay,
            Z: 0.0,
        })?;
        if !fade_time.is_zero() {
            fade(&self.root, Some(0.0), 1.0, fade_time, Duration::ZERO)?;
        }
        if spring.is_some() {
            scale(&self.root, Some(0.88), 1.0, spring, Duration::ZERO)?;
        }
        self.move_to(target, spring)
    }
    /// Spring a disappearing mini-pill smoothly BACK into the adjacent pill's edge `adjacent_edge`
    /// while fading out. `tick()` hides it once absorbed.
    pub fn absorb_into_pill(&self, adjacent_edge: Shape, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
        self.collapse_to(adjacent_edge, spring, fade_time)
    }
    pub fn pop_out(&self, time: Duration) -> Result<()> {
        self.pop_out_fluid(0.0, None, time)
    }
    /// Exact smooth reverse mirror of `pop_in_fluid`: refreshes `CenterPoint` to the live anchored
    /// origin and eases scale (`-> 0.90`), offset (`-> dy`), and opacity (`-> 0.0`) straight back
    /// with zero overshoot or bounce.
    pub fn pop_out_fluid(&self, dy: f32, _spring: Option<Spring>, time: Duration) -> Result<()> {
        if time.is_zero() || !self.visible() {
            return self.hide();
        }
        self.visible.set(false);
        self.fade_until.set(Some(Instant::now() + time));
        let (ax, ay) = self.anchor.get();
        let cur = self.shape(Instant::now()).rect;
        self.root.SetCenterPoint(Vector3 { X: cur.x + cur.w * ax, Y: cur.y + cur.h * ay, Z: 0.0 })?;
        let c = &self.gfx.compositor;
        let ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.36, Y: 0.0 }, Vector2 { X: 0.68, Y: 1.0 })?;
        for prop in SIDES {
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, 0.90, &ease)?;
            a.SetDuration(span(time))?;
            self.root.StartAnimation(prop, &a)?;
        }
        if dy != 0.0 {
            let oy = c.CreateScalarKeyFrameAnimation()?;
            oy.InsertKeyFrameWithEasingFunction(1.0, dy, &ease)?;
            oy.SetDuration(span(time))?;
            self.root.StartAnimation(h!("Offset.Y"), &oy)?;
        }
        let op = c.CreateScalarKeyFrameAnimation()?;
        op.InsertKeyFrame(0.24, 0.92)?;
        op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease)?;
        op.SetDuration(span(time))?;
        self.root.StartAnimation(h!("Opacity"), &op)
    }
    /// Liquid-gooey elastic morph opening a taskbar app group popup straight out of its exact
    /// icon rectangle `from_icon_px` into `to_card_px`:
    /// - Concentric corner radius morph (`11 DIP -> 20 DIP`),
    /// - Asymmetric squash-and-stretch elastic spring (`Scale.X` slightly leads `Scale.Y` with
    ///   `Spring { omega: 20.5, zeta: 0.58 }` -> organic liquid stretch into the card!),
    /// - Crisp opacity bloom (`115 ms`), 0% idle GPU/CPU once settled, and clean minimal fade when
    ///   `reduced == true`.
    pub(crate) fn group_morph_in_impl(
        &self,
        from_icon_px: Rect,
        to_card_px: Rect,
        scale_dpi: f32,
        reduced: bool,
    ) -> Result<()> {
        let k = scale_dpi.clamp(1.0, 3.0);
        let r_icon = (11.0 * k).min(from_icon_px.w * 0.5).min(from_icon_px.h * 0.5).max(2.0);
        let r_card = (20.0 * k).min(to_card_px.w * 0.5).min(to_card_px.h * 0.5).max(4.0);
        let from_shape = Shape { rect: from_icon_px, radius: r_icon };
        let to_shape = Shape { rect: to_card_px, radius: r_card };
        if reduced {
            self.move_to(to_shape, None)?;
            self.show()?;
            self.origin.set(Some(from_shape));
            return fade(&self.root, Some(0.0), 1.0, Duration::from_millis(80), Duration::ZERO);
        }
        self.move_to(from_shape, None)?;
        self.show()?;
        self.origin.set(Some(from_shape));

        // Anchor the elastic stretch toward the side nearest the taskbar group icon.
        let cx = from_icon_px.cx().clamp(to_card_px.x, to_card_px.right());
        let cy = if from_icon_px.cy() >= to_card_px.cy() {
            to_card_px.bottom()
        } else {
            to_card_px.y
        };
        self.root.SetCenterPoint(Vector3 { X: cx, Y: cy, Z: 0.0 })?;

        let lead_x = Spring { omega: 20.5, zeta: 0.58 };
        let lag_y = Spring { omega: 17.6, zeta: 0.62 };
        // `grow_h_leads = false` -> `px`, `w`, and corner `r` (`11 -> 20 DIP`) lead `py` and `h`.
        self.move_to_fluid(to_shape, Some(lead_x), Some(lag_y), false)?;

        // Organic liquid squash-and-stretch on root visual: Scale.X leads Scale.Y by 18 ms!
        let stretch_y = Spring { omega: 18.2, zeta: 0.56 };
        let pull_x = ((from_icon_px.cx() - to_card_px.cx()) * 0.14).clamp(-10.0 * k, 10.0 * k);
        let pull_y = ((from_icon_px.cy() - to_card_px.cy()) * 0.18).clamp(-14.0 * k, 14.0 * k);
        if pull_x.abs() > 0.25 {
            go(&self.root, h!("Offset.X"), Some(pull_x), 0.0, Some(lead_x), Duration::ZERO)?;
        }
        if pull_y.abs() > 0.25 {
            go(&self.root, h!("Offset.Y"), Some(pull_y), self.elevation.get(), Some(lead_x), Duration::ZERO)?;
        }
        go(&self.root, h!("Scale.X"), Some(0.84), 1.0, Some(lead_x), Duration::ZERO)?;
        go(&self.root, h!("Scale.Y"), Some(0.76), 1.0, Some(stretch_y), Duration::from_millis(18))?;
        fade(&self.root, Some(0.0), 1.0, Duration::from_millis(115), Duration::ZERO)
    }
    /// Exact liquid-gooey reverse of `group_morph_in_impl`: smoothly contracts the group popup
    /// `from_card_px` and pulls it straight back into its taskbar group icon rect `to_icon_px`
    /// (`20 DIP -> 11 DIP` concentric radius, asymmetric suction, solid visibility during pullback).
    /// `tick()` finishes hiding it cleanly with 0% idle GPU/CPU.
    pub(crate) fn group_morph_out_impl(
        &self,
        from_card_px: Rect,
        to_icon_px: Rect,
        scale_dpi: f32,
        reduced: bool,
    ) -> Result<()> {
        if !self.visible() {
            return self.hide();
        }
        if reduced {
            return self.pop_out(Duration::from_millis(80));
        }
        let k = scale_dpi.clamp(1.0, 3.0);
        let r_icon = (11.0 * k).min(to_icon_px.w * 0.5).min(to_icon_px.h * 0.5).max(2.0);
        let to_shape = Shape { rect: to_icon_px, radius: r_icon };
        let dur = Duration::from_millis(230);
        self.visible.set(false);
        self.fade_until.set(Some(Instant::now() + dur));
        self.root.SetCenterPoint(Vector3 { X: to_icon_px.cx(), Y: to_icon_px.cy(), Z: 0.0 })?;

        let pull_primary = Spring { omega: 24.0, zeta: 0.96 };
        let pull_secondary = Spring { omega: 21.5, zeta: 0.94 };
        // `grow_h_leads = true` -> vertical height & corner radius tuck back into the bar first,
        // with width following cleanly for liquid-droplet suction.
        self.move_to_fluid(to_shape, Some(pull_primary), Some(pull_secondary), true)?;

        let dx = ((to_icon_px.cx() - from_card_px.cx()) * 0.22).clamp(-16.0 * k, 16.0 * k);
        let dy = ((to_icon_px.cy() - from_card_px.cy()) * 0.30).clamp(-18.0 * k, 18.0 * k);
        if dx.abs() > 0.25 {
            go(&self.root, h!("Offset.X"), None, dx, Some(pull_secondary), Duration::ZERO)?;
        }
        if dy.abs() > 0.25 {
            go(&self.root, h!("Offset.Y"), None, dy, Some(pull_primary), Duration::ZERO)?;
        }
        go(&self.root, h!("Scale.X"), None, 0.84, Some(pull_secondary), Duration::ZERO)?;
        go(&self.root, h!("Scale.Y"), None, 0.74, Some(pull_primary), Duration::ZERO)?;

        let c = &self.gfx.compositor;
        let out_ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.42, Y: 0.0 }, Vector2 { X: 0.88, Y: 1.0 })?;
        let op = c.CreateScalarKeyFrameAnimation()?;
        op.InsertKeyFrame(0.38, 0.92)?;
        op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &out_ease)?;
        op.SetDuration(span(dur))?;
        self.root.StartAnimation(h!("Opacity"), &op)
    }
    /// On its way out, but still to be seen.
    pub fn leaving(&self) -> bool {
        self.fade_until.get().is_some()
    }
    /// When the current exit animation completes, if leaving.
    pub fn fade_until(&self) -> Option<Instant> {
        self.fade_until.get()
    }
    /// Finish a `pop_out`. Returns when to call again.
    pub fn tick(&self, now: Instant) -> Result<Option<Instant>> {
        match self.fade_until.get() {
            Some(t) if now >= t => self.hide().map(|_| None),
            other => Ok(other),
        }
    }
}

/// Run one number on a spring in the compositor, starting from where it is and how fast it moves.
pub fn drive(c: &Compositor, props: &CompositionPropertySet, name: &HSTRING, a: &mut Animated, target: f32, spring: Option<Spring>, now: Instant) -> Result<()> {
    let from = a.value(now);
    let v = a.go(now, target, spring);
    match spring {
        Some(s) if !a.settled(now) => {
            let x = c.CreateSpringScalarAnimation()?;
            x.SetDampingRatio(s.zeta)?;
            x.SetPeriod(span(s.period()))?;
            x.SetInitialValue(&single(from)?)?;
            x.SetInitialVelocity(v)?;
            x.SetFinalValue(&single(target)?)?;
            props.StartAnimation(name, &x)
        }
        _ => {
            props.InsertScalar(name, target)?;
            put(props, name, target)
        }
    }
}

pub fn fade(v: &impl Interface, from: Option<f32>, to: f32, time: Duration, delay: Duration) -> Result<()> {
    let v: Visual = v.cast()?;
    if time.is_zero() {
        v.SetOpacity(to)?;
        return put(&v, h!("Opacity"), to);
    }
    let c = v.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(&c)?)?;
    a.SetDuration(span(time))?;
    if !delay.is_zero() {
        a.SetDelayTime(span(delay))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    v.StartAnimation(h!("Opacity"), &a)
}

/// Both sides of a visual's size, each animated on its own: other movements touch only one of them.
const SIDES: [&HSTRING; 2] = [h!("Scale.X"), h!("Scale.Y")];

pub fn zoom(v: &impl Interface, from: Option<f32>, to: f32, time: Duration) -> Result<()> {
    let v: Visual = v.cast()?;
    let c = v.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(&c)?)?;
    a.SetDuration(span(time.max(Duration::from_millis(1))))?;
    SIDES.iter().try_for_each(|n| v.StartAnimation(n, &a))
}

/// Set one number of something that may be moving, at once. An animation surely takes the place of
/// the one before. A value set after stopping that one can get lost, because the compositor skips
/// what it believes to be there already and does not know where the animation has got to.
pub fn put(o: &impl Interface, name: &HSTRING, v: f32) -> Result<()> {
    let o: CompositionObject = o.cast()?;
    let a = o.Compositor()?.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrame(0.0, v)?;
    a.InsertKeyFrame(1.0, v)?;
    a.SetDuration(span(Duration::from_millis(1)))?;
    o.StartAnimation(name, &a)
}

/// Send one number of something to a value: on a spring that starts from where it is, as fast as it
/// moves, or from `from`; without a spring at once. It sets out `after` a while.
pub fn go(o: &impl Interface, name: &HSTRING, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration) -> Result<()> {
    let o: CompositionObject = o.cast()?;
    let c = o.Compositor()?;
    // A spring without a way to go would not even start, and leave everything as it is.
    let Some(s) = on.filter(|_| from != Some(to)) else {
        return put(&o, name, to);
    };
    let a = c.CreateSpringScalarAnimation()?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(span(s.period()))?;
    a.SetFinalValue(&single(to)?)?;
    if let Some(f) = from {
        a.SetInitialValue(&single(f)?)?;
    }
    if !after.is_zero() {
        a.SetDelayTime(span(after))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    o.StartAnimation(name, &a)
}
pub fn scale(v: &impl Interface, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration) -> Result<()> {
    SIDES.iter().try_for_each(|n| go(v, n, from, to, on, after))
}

/// Smoothly drive a scrollable container visual to vertical offset `y` (typically negative scroll
/// offset in physical pixels) directly on Windows DirectComposition's GPU compositor thread.
pub fn scroll_to(v: &impl Interface, y: f32, spring: Option<Spring>) -> Result<()> {
    go(v, h!("Offset.Y"), None, y, spring, Duration::ZERO)
}

/// Quick start, long soft landing.
pub fn ease(c: &Compositor) -> Result<CubicBezierEasingFunction> {
    c.CreateCubicBezierEasingFunction(Vector2 { X: 0.16, Y: 1.0 }, Vector2 { X: 0.3, Y: 1.0 })
}
