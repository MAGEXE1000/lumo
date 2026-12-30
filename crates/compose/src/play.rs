//! What makes the bar feel alive: coming out from under the pointer, icons that give way and hop,
//! light spreading from a click. All of it runs in the compositor. Sizes are physical pixels.
use crate::glass::{fade, go, scale, single, span, ui_color, Glass};
pub use crate::brands::{draw_ai_thinking_dots, draw_ai_working_ring};
use crate::{Bitmap, Gfx, Painter};
use lumo_motion::{Motion, Spring};
use lumo_shapes::color::Color;
use lumo_shapes::Rect;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

/// How far something is from its place, and how large.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Away {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

/// Takes a piece of glass over the edge of the screen and back. What the glass does by itself
/// happens inside, so neither has to know about the other.
pub struct Carrier {
    pub visual: ContainerVisual,
    /// From when on nothing of it can be seen.
    gone: Cell<Option<Instant>>,
}

impl Carrier {
    pub fn new(gfx: &Gfx, glass: &Glass) -> Result<Carrier> {
        let visual = gfx.compositor.CreateContainerVisual()?;
        visual.Children()?.InsertAtTop(&glass.root)?;
        glass.rest(&visual.cast()?)?;
        Ok(Carrier { visual, gone: Cell::new(None) })
    }
    /// Out of sight, at once.
    pub fn stow(&self) -> Result<()> {
        self.gone.set(Some(Instant::now()));
        fade(&self.visual, None, 0.0, Duration::ZERO, Duration::ZERO)
    }
    /// Come from there to where it belongs. If it has not quite left yet, it just turns around.
    pub fn enter(&self, from: Away, on: Option<Spring>, after: Duration, time: Duration) -> Result<()> {
        let hidden = self.gone.take().is_some_and(|t| Instant::now() >= t);
        let start = |v| hidden.then_some(v);
        let after = if hidden { after } else { Duration::ZERO };
        go(&self.visual, h!("Offset.X"), start(from.x), 0.0, on, after)?;
        go(&self.visual, h!("Offset.Y"), start(from.y), 0.0, on, after)?;
        scale(&self.visual, start(from.scale), 1.0, on, after)?;
        fade(&self.visual, start(0.0), 1.0, time, after)
    }
    /// Go there and disappear.
    pub fn leave(&self, to: Away, on: Option<Spring>, after: Duration, time: Duration) -> Result<()> {
        self.gone.set(Some(Instant::now() + after + time));
        go(&self.visual, h!("Offset.X"), None, to.x, on, after)?;
        go(&self.visual, h!("Offset.Y"), None, to.y, on, after)?;
        scale(&self.visual, None, to.scale, on, after)?;
        fade(&self.visual, None, 0.0, time, after)
    }
}

/// Leave the ground and land again, `up` pixels high, squashed a little on both occasions.
/// The centre point of the visual is where it stands.
pub fn hop(v: &Visual, up: f32, time: Duration) -> Result<()> {
    if time.is_zero() {
        return Ok(());
    }
    let c = v.Compositor()?;
    let rise = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.2, Y: 0.75 }, Vector2 { X: 0.45, Y: 1.0 })?;
    let fall = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.55, Y: 0.0 }, Vector2 { X: 0.8, Y: 0.25 })?;
    let move_through = |name: &HSTRING, keys: &[(f32, f32, &CubicBezierEasingFunction)]| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        for (t, x, e) in keys {
            a.InsertKeyFrameWithEasingFunction(*t, *x, *e)?;
        }
        a.SetDuration(span(time))?;
        v.StartAnimation(name, &a)
    };
    move_through(h!("Offset.Y"), &[(0.08, 0.0, &fall), (0.36, -up, &rise), (0.64, 0.0, &fall), (0.80, -up * 0.16, &rise), (1.0, 0.0, &fall)])?;
    move_through(h!("Scale.X"), &[(0.08, 1.08, &fall), (0.24, 0.95, &rise), (0.60, 0.98, &fall), (0.70, 1.10, &rise), (1.0, 1.0, &rise)])?;
    move_through(h!("Scale.Y"), &[(0.08, 0.88, &fall), (0.24, 1.07, &rise), (0.60, 1.02, &fall), (0.70, 0.88, &rise), (1.0, 1.0, &rise)])
}
/// Subtle tactile macOS-style taskbar icon hop on app launch.
/// Uses a spring vertical impulse away from the bar edge (`edge_bottom = true` hops upward)
/// paired with a gentle scale pop (`1.08 -> 1.0`), running 100% on the GPU compositor.
pub fn icon_bounce(v: &Visual, edge_bottom: bool, spring: Option<Spring>) -> Result<()> {
    let Some(s) = spring else { return Ok(()) };
    let dir = if edge_bottom { -1.0 } else { 1.0 };
    let a = v.Compositor()?.CreateSpringScalarAnimation()?;
    a.SetDampingRatio(s.zeta.clamp(0.55, 0.90))?;
    a.SetPeriod(span(s.period()))?;
    a.SetFinalValue(&single(0.0)?)?;
    // Crisp ~9–11px dock hop with natural spring return.
    a.SetInitialVelocity(dir * 10.5 * s.omega * 2.1)?;
    v.StartAnimation(h!("Offset.Y"), &a)?;
    scale(v, Some(1.08), 1.0, Some(s), Duration::ZERO)
}

/// Sink by about `down` pixels and come back up: what it stands for went away.
pub fn dip(v: &Visual, down: f32, on: Option<Spring>) -> Result<()> {
    let Some(s) = on else { return Ok(()) };
    let a = v.Compositor()?.CreateSpringScalarAnimation()?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(span(s.period()))?;
    a.SetFinalValue(&single(0.0)?)?;
    a.SetInitialVelocity(down * s.omega * 1.7)?;
    v.StartAnimation(h!("Offset.Y"), &a)?;
    scale(v, None, 1.0, on, Duration::ZERO)
}

/// Round light, fading towards its rim.
fn light(c: &Compositor, col: Color) -> Result<CompositionRadialGradientBrush> {
    let b = c.CreateRadialGradientBrush()?;
    for (at, k) in [(0.0, 1.0), (0.35, 0.62), (0.7, 0.18), (1.0, 0.0)] {
        b.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, ui_color(col.alpha(col.a * k)))?)?;
    }
    Ok(b)
}

/// Something in the air above everything else, with its shadow. `w` and `h` as they are on the screen.
fn afloat(gfx: &Rc<Gfx>, w: f32, h: f32, k: f32, draw: impl Fn(&mut Painter)) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    let l = gfx.layer()?;
    l.paint(w / k, h / k, k, draw)?;
    let shadow = c.CreateDropShadow()?;
    shadow.SetMask(l.brush())?;
    shadow.SetBlurRadius(26.0 * k)?;
    shadow.SetOffset(Vector3 { X: 0.0, Y: 8.0 * k, Z: 0.0 })?;
    shadow.SetOpacity(0.45)?;
    l.visual.SetShadow(&shadow)?;
    let v = c.CreateContainerVisual()?;
    v.Children()?.InsertAtTop(&l.visual)?;
    Ok(v)
}

/// What hangs on the pointer while it is dragged. It leans back from the way it goes.
pub struct Held {
    /// Its origin is the pointer.
    pub root: ContainerVisual,
    body: ContainerVisual,
}
impl Held {
    /// `grip` is the place in the picture the pointer has it by.
    pub fn new(gfx: &Rc<Gfx>, b: &Bitmap, (w, h): (f32, f32), grip: (f32, f32), k: f32, spring: Option<Spring>) -> Result<Held> {
        let body = afloat(gfx, w, h, k, |p| p.image(b, p.area(), 0.0, 1.0))?;
        body.SetCenterPoint(Vector3 { X: grip.0, Y: grip.1, Z: 0.0 })?;
        body.SetOffset(Vector3 { X: -grip.0, Y: -grip.1, Z: 0.0 })?;
        // The place below it can still be made out.
        body.SetOpacity(0.92)?;
        if spring.is_some() {
            scale(&body, Some(1.18), 1.0, spring, Duration::ZERO)?;
        }
        let root = gfx.compositor.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&body)?;
        Ok(Held { root, body })
    }
    pub fn at(&self, x: f32, y: f32) -> Result<()> {
        self.root.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })
    }
    pub fn lean(&self, degrees: f32, spring: Option<Spring>) -> Result<()> {
        go(&self.body, h!("RotationAngleInDegrees"), None, degrees, spring, Duration::ZERO)
    }
    /// It goes into what it was dropped on.
    pub fn leave(&self, spring: Option<Spring>, time: Duration) -> Result<()> {
        scale(&self.body, None, 0.35, spring, Duration::ZERO)?;
        fade(&self.body, None, 0.0, time, Duration::ZERO)
    }
}

/// A picture that flies from one place to another and shrinks on the way. `from` and `to` have the
/// same shape. A `fresh` one pops up where it starts. It is gone when `time` is over.
#[allow(clippy::too_many_arguments)]
pub fn fly(gfx: &Rc<Gfx>, b: &Bitmap, k: f32, from: Rect, to: Rect, radius: f32, fresh: bool, time: Duration) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    // It lands with the corners of the place it lands on.
    let q = radius * from.w / to.w.max(1.0);
    let v = afloat(gfx, from.w, from.h, k, |p| {
        let a = p.area();
        p.image(b, a, q / k, 1.0);
        p.stroke(a, q / k, 1.0, Color::WHITE.alpha(0.08));
    })?;
    // The way starts slowly and ends fast on one axis, the other way round on the other: a curve.
    let ease = |a: (f32, f32), b: (f32, f32)| c.CreateCubicBezierEasingFunction(Vector2 { X: a.0, Y: a.1 }, Vector2 { X: b.0, Y: b.1 });
    let (pop, side, down) = (ease((0.2, 0.9), (0.3, 1.0))?, ease((0.5, 0.0), (0.3, 1.0))?, ease((0.6, -0.12), (0.45, 1.0))?);
    let small = to.w / from.w.max(1.0);
    let keys = |name: &HSTRING, start: f32, there: f32, end: f32, on: &CubicBezierEasingFunction| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        if fresh {
            a.InsertKeyFrame(0.0, start)?;
            a.InsertKeyFrameWithEasingFunction(0.24, there, &pop)?;
        } else {
            a.InsertKeyFrame(0.0, there)?;
        }
        a.InsertKeyFrameWithEasingFunction(1.0, end, on)?;
        a.SetDuration(span(time))?;
        v.StartAnimation(name, &a)
    };
    let (x, y) = (from.cx() - from.w * 0.35, from.cy() - from.h * 0.35);
    keys(h!("Offset.X"), x, from.x, to.x, &side)?;
    keys(h!("Offset.Y"), y, from.y, to.y, &down)?;
    keys(h!("Scale.X"), 0.7, 1.0, small, &side)?;
    keys(h!("Scale.Y"), 0.7, 1.0, small, &side)?;
    if fresh {
        let a = c.CreateScalarKeyFrameAnimation()?;
        [(0.0, 0.0), (0.12, 1.0), (1.0, 1.0)].iter().try_for_each(|(t, o)| a.InsertKeyFrame(*t, *o))?;
        a.SetDuration(span(time))?;
        v.StartAnimation(h!("Opacity"), &a)?;
    }
    Ok(v)
}

/// GPU-composited Apple-style app open-from-icon (`opening = true`) and collapse-to-icon
/// (`opening = false`) morph animation anchored directly to the exact taskbar icon center.
///
/// - **Open / Restore (`opening = true`)**: genie/zoom-glides smoothly out from the exact taskbar
///   icon center (`scale 0.14 -> 1.0`, center gliding from `icon_rect` to `window_rect`, crisp
///   opacity `0.0 -> 1.0` in first 35%, zero dizzying overshoot, zero blur, silky 260ms curve).
/// - **Minimize / Close (`opening = false`)**: exact buttery reverse (`scale 1.0 -> 0.14`, center
///   gliding straight INTO `icon_rect`, holding opacity solid until `t = 0.78` so you literally
///   watch the window tuck cleanly into its taskbar icon like macOS).
///
/// Returns `ContainerVisual`; for deterministic immediate VRAM/RAM release on completion, use
/// `WindowMorph::new` + `WindowMorph::release()`.
#[allow(clippy::too_many_arguments)]
pub fn apple_morph(
    gfx: &Rc<Gfx>,
    shot: Option<&Bitmap>,
    icon: Option<&Bitmap>,
    bg: Color,
    k: f32,
    from: Rect,
    to: Rect,
    opening: bool,
    spring: Option<Spring>,
    time: Duration,
) -> Result<ContainerVisual> {
    Ok(WindowMorph::new(gfx, shot, icon, bg, k, from, to, opening, spring, time)?.into_visual())
}

/// Owned handle to a running Apple-style window open/minimize/close morph animation.
/// Keeps its Direct2D backing `Layer` surfaces alive for the duration of the flight and guarantees
/// deterministic `Layer::release()` when dropped or explicitly released (`< 20 MB` RAM discipline).
pub struct WindowMorph {
    pub visual: ContainerVisual,
    layers: Vec<crate::gfx::Layer>,
}

impl WindowMorph {
    /// Start a butter-smooth macOS-style icon-anchored open (`opening = true`, `from = icon_rect`,
    /// `to = window_rect`) or minimize/close (`opening = false`, `from = window_rect`,
    /// `to = icon_rect`) morph animation.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gfx: &Rc<Gfx>,
        shot: Option<&Bitmap>,
        icon: Option<&Bitmap>,
        bg: Color,
        k: f32,
        from: Rect,
        to: Rect,
        opening: bool,
        _spring: Option<Spring>,
        time: Duration,
    ) -> Result<WindowMorph> {
        let c = &gfx.compositor;
        let (win_rect, icon_rect) = if opening { (to, from) } else { (from, to) };
        let bw = win_rect.w.max(32.0);
        let bh = win_rect.h.max(32.0);
        // Cap backing bitmap to <= 384 px max edge so peak transient RAM stays tiny (< 590 KB).
        let tex_scale = (384.0 / bw.max(bh)).min(1.0);
        let tw = (bw * tex_scale).round().max(32.0);
        let th = (bh * tex_scale).round().max(32.0);
        let rad = (14.0 * k * tex_scale).clamp(6.0, 20.0);

        let mut layers = Vec::with_capacity(1);
        let layer = gfx.layer()?;
        layer.paint(tw, th, 1.0, |p| {
            let a = p.area();
            if let Some(b) = shot {
                p.image(b, a, rad, 1.0);
                p.stroke(a, rad, 1.0, Color::WHITE.alpha(0.14));
            } else {
                p.fill(a, rad, bg.alpha(0.96));
                p.stroke(a, rad, 1.0, Color::WHITE.alpha(0.12));
                if let Some(ic) = icon {
                    let s = (a.w.min(a.h) * 0.24).clamp(28.0, 72.0);
                    p.image_fit(ic, a.center(s, s), 0.96);
                }
            }
        })?;
        layer.stretch()?;
        layer.visual.SetSize(Vector2 { X: bw, Y: bh })?;

        let card = c.CreateContainerVisual()?;
        card.SetSize(Vector2 { X: bw, Y: bh })?;
        card.SetCenterPoint(Vector3 { X: bw * 0.5, Y: bh * 0.5, Z: 0.0 })?;
        card.Children()?.InsertAtTop(&layer.visual)?;
        layers.push(layer);

        // Soft ambient shadow (zero extra texture allocation).
        let shadow_vis = c.CreateSpriteVisual()?;
        let shadow = c.CreateDropShadow()?;
        shadow.SetBlurRadius(18.0 * k)?;
        shadow.SetOffset(Vector3 { X: 0.0, Y: 6.0 * k, Z: 0.0 })?;
        shadow.SetOpacity(0.24)?;
        shadow_vis.SetOffset(Vector3 { X: 2.0, Y: 2.0, Z: 0.0 })?;
        shadow_vis.SetSize(Vector2 { X: (bw - 4.0).max(1.0), Y: (bh - 4.0).max(1.0) })?;
        shadow_vis.SetShadow(&shadow)?;
        card.Children()?.InsertAtBottom(&shadow_vis)?;

        let v = c.CreateContainerVisual()?;
        v.Children()?.InsertAtTop(&card)?;

        let ease = |a: (f32, f32), b: (f32, f32)| c.CreateCubicBezierEasingFunction(Vector2 { X: a.0, Y: a.1 }, Vector2 { X: b.0, Y: b.1 });
        let run_kf = |target: &ContainerVisual, prop: &HSTRING, a0: f32, a1: f32, e: &CubicBezierEasingFunction| -> Result<()> {
            let anim = c.CreateScalarKeyFrameAnimation()?;
            anim.InsertKeyFrame(0.0, a0)?;
            anim.InsertKeyFrameWithEasingFunction(1.0, a1, e)?;
            anim.SetDuration(span(time))?;
            target.StartAnimation(prop, &anim)
        };

        // Because `CenterPoint` sits at `(bw * 0.5, bh * 0.5)`, `Offset = (icon_x, icon_y)` places
        // the shrunken card's center dead-on `(icon_rect.cx(), icon_rect.cy())` regardless of scale.
        const MIN_SCALE: f32 = 0.14;
        let icon_x = icon_rect.cx() - bw * 0.5;
        let icon_y = icon_rect.cy() - bh * 0.5;

        if opening {
            // Open / Restore: genie-glide out of the exact taskbar icon center to full window rect.
            // Subtle X/Y curve phase gives a natural macOS lift arc with zero dizzying overshoot.
            let open_x = ease((0.18, 0.96), (0.30, 1.0))?;
            let open_y = ease((0.14, 0.90), (0.26, 1.0))?;
            let open_sx = ease((0.16, 0.98), (0.28, 1.0))?;
            let open_sy = ease((0.20, 0.92), (0.30, 1.0))?;
            run_kf(&card, h!("Offset.X"), icon_x, win_rect.x, &open_x)?;
            run_kf(&card, h!("Offset.Y"), icon_y, win_rect.y, &open_y)?;
            run_kf(&card, h!("Scale.X"), MIN_SCALE, 1.0, &open_sx)?;
            run_kf(&card, h!("Scale.Y"), MIN_SCALE, 1.0, &open_sy)?;
            // Crisp smooth opacity 0.0 -> 1.0 in first 35%, then seamless dissolve handoff to HWND.
            let op_in = ease((0.18, 0.88), (0.35, 1.0))?;
            let op_out = ease((0.40, 0.0), (0.85, 1.0))?;
            let op = c.CreateScalarKeyFrameAnimation()?;
            op.InsertKeyFrame(0.0, 0.0)?;
            op.InsertKeyFrameWithEasingFunction(0.35, 1.0, &op_in)?;
            op.InsertKeyFrame(0.86, 1.0)?;
            op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &op_out)?;
            op.SetDuration(span(time))?;
            v.StartAnimation(h!("Opacity"), &op)?;
        } else {
            // Minimize / Close: exact buttery reverse tucked straight INTO the taskbar icon center.
            let close_x = ease((0.32, 0.0), (0.20, 1.0))?;
            let close_y = ease((0.40, 0.0), (0.18, 1.0))?;
            let close_sx = ease((0.34, 0.0), (0.18, 1.0))?;
            let close_sy = ease((0.26, 0.0), (0.22, 1.0))?;
            run_kf(&card, h!("Offset.X"), win_rect.x, icon_x, &close_x)?;
            run_kf(&card, h!("Offset.Y"), win_rect.y, icon_y, &close_y)?;
            run_kf(&card, h!("Scale.X"), 1.0, MIN_SCALE, &close_sx)?;
            run_kf(&card, h!("Scale.Y"), 1.0, MIN_SCALE, &close_sy)?;
            // Hold opacity solid until t = 0.78 so you literally watch it tuck right into the icon.
            let op_out = ease((0.45, 0.0), (0.85, 1.0))?;
            let op = c.CreateScalarKeyFrameAnimation()?;
            op.InsertKeyFrame(0.0, 1.0)?;
            op.InsertKeyFrame(0.78, 1.0)?;
            op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &op_out)?;
            op.SetDuration(span(time))?;
            v.StartAnimation(h!("Opacity"), &op)?;
        }

        Ok(WindowMorph { visual: v, layers })
    }

    /// Release all Direct2D drawing surfaces immediately so transient VRAM/RAM drops to 0.
    pub fn release(&mut self) {
        for l in &self.layers {
            l.release();
        }
        self.layers.clear();
    }

    /// Consume into the underlying `ContainerVisual` (backward compatibility for `apple_morph` / `window_flight`).
    pub fn into_visual(mut self) -> ContainerVisual {
        // Keep the SurfaceBrushes alive inside the visual tree until the visual is removed.
        let v = self.visual.clone();
        self.layers.clear();
        v
    }
}

impl Drop for WindowMorph {
    fn drop(&mut self) {
        self.release();
    }
}

/// Convenience wrapper for `apple_morph` using smooth default curves (preserves existing signature).
#[allow(clippy::too_many_arguments)]
pub fn window_flight(
    gfx: &Rc<Gfx>,
    shot: Option<&Bitmap>,
    icon: Option<&Bitmap>,
    bg: Color,
    k: f32,
    from: Rect,
    to: Rect,
    opening: bool,
    time: Duration,
) -> Result<ContainerVisual> {
    apple_morph(gfx, shot, icon, bg, k, from, to, opening, None, time)
}

/// Light that spreads from the point of a click inside a rounded place. Stays for `time`.
pub fn bloom(gfx: &Gfx, r: Rect, radius: f32, at: (f32, f32), col: Color, time: Duration) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    let spot = c.CreateContainerVisual()?;
    spot.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
    spot.SetSize(Vector2 { X: r.w, Y: r.h })?;
    let geo = c.CreateRoundedRectangleGeometry()?;
    geo.SetSize(Vector2 { X: r.w, Y: r.h })?;
    let q = radius.min(r.w / 2.0).min(r.h / 2.0);
    geo.SetCornerRadius(Vector2 { X: q, Y: q })?;
    spot.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;
    let (x, y) = (at.0 - r.x, at.1 - r.y);
    // As far as the furthest corner.
    let reach = x.max(r.w - x).hypot(y.max(r.h - y)) * 1.35;
    let v = c.CreateSpriteVisual()?;
    v.SetSize(Vector2 { X: reach * 2.0, Y: reach * 2.0 })?;
    v.SetOffset(Vector3 { X: x - reach, Y: y - reach, Z: 0.0 })?;
    v.SetCenterPoint(Vector3 { X: reach, Y: reach, Z: 0.0 })?;
    v.SetBrush(&light(c, col)?)?;
    spot.Children()?.InsertAtTop(&v)?;
    crate::glass::zoom(&v, Some(0.12), 1.0, time)?;
    shine(&v, &[(0.0, 0.7), (0.15, 1.0), (0.4, 0.75), (1.0, 0.0)], time)?;
    Ok(spot)
}
/// Brightness over time.
fn shine(v: &SpriteVisual, keys: &[(f32, f32)], time: Duration) -> Result<()> {
    let a = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
    keys.iter().try_for_each(|(t, k)| a.InsertKeyFrame(*t, *k))?;
    a.SetDuration(span(time))?;
    v.StartAnimation(h!("Opacity"), &a)
}

/// Inert placeholder kept for API stability; Smooth uses clean matte surfaces with zero
/// edge hover glow (no blue radial bloom on screen edge touch).
pub struct Touch {
    pub visual: SpriteVisual,
}
impl Touch {
    pub fn new(gfx: &Gfx, _size: (f32, f32), _col: Color) -> Result<Touch> {
        let visual = gfx.compositor.CreateSpriteVisual()?;
        visual.SetIsVisible(false)?;
        visual.SetOpacity(0.0)?;
        Ok(Touch { visual })
    }
    /// Intentionally a no-op so hovering the screen edge never flashes a colored glow.
    pub fn at(&self, _x: f32, _y: f32, _time: Duration) -> Result<()> {
        Ok(())
    }
}

/// Smooth same-card content swap (multi-notification morph, left-click bar menu morph, sub-panel
/// transitions): slides & fades `leaving` out slightly while springing `entering` cleanly in.
pub fn crossfade_slide(
    entering: &Visual,
    leaving: Option<&Visual>,
    dx: f32,
    dy: f32,
    spring: Option<Spring>,
    in_time: Duration,
    out_time: Duration,
) -> Result<()> {
    if let Some(old) = leaving {
        fade(old, None, 0.0, out_time, Duration::ZERO)?;
        if dx != 0.0 {
            go(old, h!("Offset.X"), None, -dx * 0.45, spring, Duration::ZERO)?;
        }
        if dy != 0.0 {
            go(old, h!("Offset.Y"), None, dy * 0.65, spring, Duration::ZERO)?;
        }
    }
    let delay = if leaving.is_some() { out_time.mul_f32(0.28) } else { Duration::ZERO };
    fade(entering, Some(0.0), 1.0, in_time, delay)?;
    if dx != 0.0 {
        go(entering, h!("Offset.X"), Some(dx), 0.0, spring, delay)?;
    }
    if dy != 0.0 {
        go(entering, h!("Offset.Y"), Some(-dy * 0.65), 0.0, spring, delay)?;
    }
    Ok(())
}

/// Animate a newly inserted list row (e.g. To-do item added) sliding & scaling in cleanly.
pub fn row_enter(v: &Visual, from_dy: f32, spring: Option<Spring>, fade_time: Duration, delay: Duration) -> Result<()> {
    fade(v, Some(0.0), 1.0, fade_time, delay)?;
    if from_dy != 0.0 {
        go(v, h!("Offset.Y"), Some(from_dy), 0.0, spring, delay)?;
    }
    go(v, h!("Scale.Y"), Some(0.90), 1.0, spring, delay)
}

/// Animate a removed list row (e.g. To-do item deleted) collapsing cleanly before removal.
pub fn row_exit(v: &Visual, to_dy: f32, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
    fade(v, None, 0.0, fade_time, Duration::ZERO)?;
    if to_dy != 0.0 {
        go(v, h!("Offset.Y"), None, to_dy, spring, Duration::ZERO)?;
    }
    go(v, h!("Scale.Y"), None, 0.86, spring, Duration::ZERO)
}

/// Subtle tactile scale pulse when checking off a To-do item or confirming a quick toggle.
pub fn row_pulse(v: &Visual, spring: Option<Spring>) -> Result<()> {
    let Some(s) = spring else { return Ok(()) };
    scale(v, Some(1.10), 1.0, Some(s), Duration::ZERO)
}

/// Smooth horizontal preset chip arrival (e.g. Focus Timer `15 min` / `25 min` / `50 min`
/// expanding out to the right of the timer dial).
pub fn expand_chip(v: &Visual, from_dx: f32, spring: Option<Spring>, fade_time: Duration, delay: Duration) -> Result<()> {
    fade(v, Some(0.0), 1.0, fade_time, delay)?;
    if from_dx != 0.0 {
        go(v, h!("Offset.X"), Some(from_dx), 0.0, spring, delay)?;
    }
    scale(v, Some(0.88), 1.0, spring, delay)
}

/// Smooth in-place pop-in for Timer preset chips (`5 / 15 / 25 / 50 min`) spawned right at their
/// target coordinates beside the Timer dial (scales `0.90 -> 1.0` + fades in place; zero fly-in).
pub fn pop_in_place(v: &Visual, spring: Option<Spring>, fade_time: Duration, delay: Duration) -> Result<()> {
    fade(v, Some(0.0), 1.0, fade_time, delay)?;
    scale(v, Some(0.90), 1.0, spring, delay)
}

/// GPU `InsetClip` horizontal reveal/collapse (`RightInset: width <-> 0`), ideal for expanding
/// timer presets to the right without distorting text.
pub fn reveal_x(v: &Visual, width: f32, open: bool, spring: Option<Spring>, fade_time: Duration, delay: Duration) -> Result<()> {
    let c = v.Compositor()?;
    let clip = c.CreateInsetClip()?;
    v.SetClip(&clip)?;
    let (from, to) = if open { (width.max(0.0), 0.0) } else { (0.0, width.max(0.0)) };
    go(&clip, h!("RightInset"), Some(from), to, spring, delay)?;
    fade(v, Some(if open { 0.0 } else { 1.0 }), if open { 1.0 } else { 0.0 }, fade_time, delay)
}

/// GPU `InsetClip` vertical reveal/collapse (`BottomInset: height <-> 0`), ideal for expanding
/// or collapsing rows and drawers cleanly at 0% CPU.
pub fn reveal_y(v: &Visual, height: f32, open: bool, spring: Option<Spring>, fade_time: Duration, delay: Duration) -> Result<()> {
    let c = v.Compositor()?;
    let clip = c.CreateInsetClip()?;
    v.SetClip(&clip)?;
    let (from, to) = if open { (height.max(0.0), 0.0) } else { (0.0, height.max(0.0)) };
    go(&clip, h!("BottomInset"), Some(from), to, spring, delay)?;
    fade(v, Some(if open { 0.0 } else { 1.0 }), if open { 1.0 } else { 0.0 }, fade_time, delay)
}

/// GPU staggered entrance bounce for Home cards, Start app tiles, Start search bar, and Settings
/// cards: rises smoothly up from `rise_px` below while springing `from_scale -> 1.0` and fading
/// cleanly in after `delay`, running 100% on Windows DirectComposition (0% CPU frames).
///
/// Apply to a local-origin child visual (e.g. `layer.visual` inside `holder -> wave -> layer.visual`)
/// so its resting `Offset` stays `(0, 0)` and never interferes with `holder` slot glides.
pub fn card_enter(v: &Visual, rise_px: f32, from_scale: f32, spring: Option<Spring>, fade_time: Duration, delay: Duration) -> Result<()> {
    let Some(s) = spring else {
        fade(v, None, 1.0, Duration::ZERO, Duration::ZERO)?;
        return scale(v, None, 1.0, None, Duration::ZERO);
    };
    fade(v, Some(0.0), 1.0, fade_time.max(Duration::from_millis(80)), delay)?;
    if rise_px.abs() > 0.01 {
        go(v, h!("Offset.Y"), Some(rise_px), 0.0, Some(s), delay)?;
    }
    let from_scale = from_scale.clamp(0.5, 1.0);
    if (1.0 - from_scale).abs() > 1e-3 {
        scale(v, Some(from_scale), 1.0, Some(s), delay)?;
    }
    Ok(())
}

/// Staggered 120Hz DirectComposition GPU cascade bounce for one horizontal content band (`i = 0, 1, 2, ...`)
/// inside an opening panel or menu (0 extra RAM, 0% idle CPU, skipped when `reduced == true`):
/// - Delay: `(band_index * 24).min(120)` ms
/// - `Offset.Y`: `base_y_px + 12 DIP -> base_y_px` via silky bouncy spring (`omega = 21.5, zeta = 0.62`)
/// - `Scale`: `(0.97, 0.97) -> (1.0, 1.0)` centered on the band
/// - `Opacity`: `0.0 -> 1.0` (`120 ms` ease-out)
pub fn band_cascade(
    v: &Visual,
    band_index: usize,
    base_y_px: f32,
    band_w_px: f32,
    band_h_px: f32,
    scale_dpi: f32,
    reduced: bool,
) -> Result<()> {
    v.SetCenterPoint(Vector3 { X: band_w_px * 0.5, Y: band_h_px * 0.5, Z: 0.0 })?;
    if reduced {
        v.SetOffset(Vector3 { X: 0.0, Y: base_y_px, Z: 0.0 })?;
        v.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
        v.SetOpacity(1.0)?;
        return Ok(());
    }
    let delay = Duration::from_millis((band_index as u64 * 24).min(120));
    let spring = Some(Spring { omega: 21.5, zeta: 0.62 });
    let rise_px = 12.0 * scale_dpi;
    fade(v, Some(0.0), 1.0, Duration::from_millis(120), delay)?;
    go(v, h!("Offset.Y"), Some(base_y_px + rise_px), base_y_px, spring, delay)?;
    scale(v, Some(0.97), 1.0, spring, delay)
}

/// Immediately stop any running `band_cascade` animations on `v` and snap it to exact integer
/// pixel `Offset.Y = base_y_px`, `Scale = (1, 1, 1)`, `Opacity = 1.0`.
/// Prevents DirectComposition animations from holding stale pre-resize band offsets!
pub fn stop_band_cascade(v: &Visual, base_y_px: f32) -> Result<()> {
    let _ = v.StopAnimation(h!("Offset.Y"));
    let _ = v.StopAnimation(h!("Scale.X"));
    let _ = v.StopAnimation(h!("Scale.Y"));
    let _ = v.StopAnimation(h!("Opacity"));
    v.SetOffset(Vector3 { X: 0.0, Y: base_y_px, Z: 0.0 })?;
    v.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
    v.SetOpacity(1.0)
}

/// Tactile bouncy hover scale grow/settle for interactive cards (e.g. Timer / To-do cards).
pub fn hover_scale(v: &Visual, hovered: bool, target_scale: f32, spring: Option<Spring>) -> Result<()> {
    let to = if hovered { target_scale.clamp(1.0, 1.08) } else { 1.0 };
    scale(v, None, to, spring, Duration::ZERO)
}

/// Tactile `1.06×` bloom on a Start app/group drop target while dragging an app over its center,
/// settling smoothly back to `1.0` when leaving or dropping.
pub fn group_target_bloom(v: &Visual, active: bool, spring: Option<Spring>) -> Result<()> {
    scale(v, None, if active { 1.06 } else { 1.0 }, spring, Duration::ZERO)
}

/// Crisp confirmation spring pop (`1.10 -> 1.0`) when a dragged app merges into a Start group
/// or a group folder opens in-place.
pub fn group_merge_pop(v: &Visual, spring: Option<Spring>) -> Result<()> {
    let Some(s) = spring else { return scale(v, None, 1.0, None, Duration::ZERO) };
    scale(v, Some(1.10), 1.0, Some(s), Duration::ZERO)
}

/// Liquid-gooey elastic morph opening a taskbar app group popup straight out of its exact
/// icon rectangle `from_icon_px` inside `Island::Apps` into `to_card_px`:
/// - Concentric corner radius (`11 DIP -> 20 DIP`),
/// - Asymmetric squash-and-stretch elastic spring (`Scale.X` slightly leads `Scale.Y` with
///   `Spring { omega: 20.5, zeta: 0.58 }` -> organic liquid stretch into the card!),
/// - 0% idle GPU/CPU once settled and crisp instant/fade fallback when `reduced == true`.
pub fn group_morph_in(
    glass: &Glass,
    from_icon_px: Rect,
    to_card_px: Rect,
    scale_dpi: f32,
    reduced: bool,
) -> Result<()> {
    glass.group_morph_in_impl(from_icon_px, to_card_px, scale_dpi, reduced)
}

/// Liquid-gooey elastic reverse morph contracting a taskbar app group popup `from_card_px`
/// smoothly back into its exact group icon rectangle `to_icon_px` inside `Island::Apps`
/// (`20 DIP -> 11 DIP` concentric corners, smooth suction pullback, `glass.tick(now)` hides on
/// completion with 0% idle GPU/CPU).
pub fn group_morph_out(
    glass: &Glass,
    from_card_px: Rect,
    to_icon_px: Rect,
    scale_dpi: f32,
    reduced: bool,
) -> Result<()> {
    glass.group_morph_out_impl(from_card_px, to_icon_px, scale_dpi, reduced)
}

/// Smooth GPU-composited vertical scroll helper (runs on DirectComposition's 60–120Hz thread with
/// zero CPU stutter across mouse wheel notches and precision touchpad deltas).
pub fn scroll_to(v: &Visual, y: f32, spring: Option<Spring>) -> Result<()> {
    crate::glass::scroll_to(v, y, spring)
}

/// Immediately spring-glide a slider fill visual's width (`Size.X` in physical pixels) on the GPU
/// compositor so both pointer drags and Volume/Brightness Fn-key steps glide smoothly without steps.
pub fn slider_to(v: &Visual, width_px: f32, spring: Option<Spring>) -> Result<()> {
    go(v, h!("Size.X"), None, width_px.max(0.0), spring, Duration::ZERO)
}

/// Tactile welcome absorption pulse (`1.0 -> 1.055 -> 1.0`) played on the receiving bar island
/// right as a `ClipDrop` copy droplet lands into it.
pub fn island_absorb_pulse(v: &Visual, spring: Option<Spring>) -> Result<()> {
    let Some(s) = spring else {
        return scale(v, None, 1.0, None, Duration::ZERO);
    };
    let c = v.Compositor()?;
    let peak = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.18, Y: 0.96 }, Vector2 { X: 0.34, Y: 1.0 })?;
    let settle = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.25, Y: 0.92 }, Vector2 { X: 0.38, Y: 1.0 })?;
    let dur = span(Duration::from_secs_f32((0.24 * (22.0 / s.omega.max(8.0))).clamp(0.16, 0.34)));
    for prop in [h!("Scale.X"), h!("Scale.Y")] {
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, 1.0)?;
        a.InsertKeyFrameWithEasingFunction(0.32, 1.055, &peak)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 1.0, &settle)?;
        a.SetDuration(dur)?;
        v.StartAnimation(prop, &a)?;
    }
    Ok(())
}

/// Butter-smooth horizontal page swipe entrance for Quick Settings, Start & Tools pagination.
/// `dir > 0` slides in from the right (swiping to next page); `dir < 0` slides in from the left.
pub fn page_swipe_in(v: &Visual, dir: i8, width_px: f32, spring: Option<Spring>) -> Result<()> {
    let Some(s) = spring else {
        crate::glass::put(v, h!("Offset.X"), 0.0)?;
        return fade(v, None, 1.0, Duration::ZERO, Duration::ZERO);
    };
    let sign = if dir < 0 { -1.0 } else { 1.0 };
    // Subtle proportional slide (~30% of page width, clamped so wide panels never feel dizzying).
    let start_x = sign * (width_px.abs() * 0.30).clamp(24.0, 140.0);
    go(v, h!("Offset.X"), Some(start_x), 0.0, Some(s), Duration::ZERO)?;
    fade(v, Some(0.0), 1.0, Duration::from_millis(140), Duration::ZERO)
}

/// Isolated sub-container horizontal swipe transition for swiping ONLY a tile deck (Quick Actions
/// grid, Mail category list, Start pages) while surrounding headers, sliders, and tabs remain
/// 100% rock-steady with ZERO flicker.
///
/// - `outgoing` slides smoothly out to `-dir * width * 0.38` while softening opacity `1 -> 0` over
///   `fade_time` (`~140 ms`).
/// - `incoming` springs smoothly in from `+dir * width * 0.45 -> 0.0` with a subtle `0.97 -> 1.0`
///   scale bloom and crisp `0 -> 1` fade on `spring` (use `Motion::page_swipe()`).
///
/// Both visuals should live inside a clipped deck container (`InsetClip`) so travel stays strictly
/// bounded inside the sub-container!
pub fn swipe_deck_transition(
    outgoing: &Visual,
    incoming: &Visual,
    dir: i8,
    width_px: f32,
    spring: Option<Spring>,
    fade_time: Duration,
) -> Result<()> {
    let w = width_px.abs().max(40.0);
    let sign = if dir < 0 { -1.0 } else { 1.0 };
    let Some(s) = spring else {
        crate::glass::put(outgoing, h!("Offset.X"), -sign * w * 0.38)?;
        fade(outgoing, None, 0.0, Duration::ZERO, Duration::ZERO)?;
        crate::glass::put(incoming, h!("Offset.X"), 0.0)?;
        scale(incoming, None, 1.0, None, Duration::ZERO)?;
        return fade(incoming, None, 1.0, Duration::ZERO, Duration::ZERO);
    };
    let out_dur = if fade_time.is_zero() { Duration::from_millis(140) } else { fade_time };
    let c = outgoing.Compositor()?;
    let out_ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.32, Y: 0.0 }, Vector2 { X: 0.68, Y: 1.0 })?;
    let out_x = c.CreateScalarKeyFrameAnimation()?;
    out_x.InsertKeyFrameWithEasingFunction(1.0, -sign * w * 0.38, &out_ease)?;
    out_x.SetDuration(span(out_dur))?;
    outgoing.StartAnimation(h!("Offset.X"), &out_x)?;
    fade(outgoing, None, 0.0, out_dur, Duration::ZERO)?;

    go(incoming, h!("Offset.X"), Some(sign * w * 0.45), 0.0, Some(s), Duration::ZERO)?;
    scale(incoming, Some(0.97), 1.0, Some(s), Duration::ZERO)?;
    fade(incoming, Some(0.0), 1.0, out_dur.mul_f32(0.85), Duration::ZERO)
}

/// Lightweight GPU-only breathing opacity & scale pulse (`Opacity 0.65 <-> 1.0`, `Scale 0.96 <-> 1.05`,
/// `1.4 s` smooth sine easing) for the AI Limits island / indicator while an agent is actively working.
/// Passing `active = false` stops all repeating animations immediately (0% GPU/CPU wakeups) and
/// settles back cleanly to `(Opacity = 1.0, Scale = 1.0)`.
pub fn working_pulse(v: &Visual, active: bool) -> Result<()> {
    if !active {
        v.StopAnimation(h!("Opacity"))?;
        v.StopAnimation(h!("Scale.X"))?;
        v.StopAnimation(h!("Scale.Y"))?;
        fade(v, None, 1.0, Duration::from_millis(140), Duration::ZERO)?;
        return crate::glass::zoom(v, None, 1.0, Duration::from_millis(140));
    }
    let c = v.Compositor()?;
    let sine = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.42, Y: 0.0 }, Vector2 { X: 0.58, Y: 1.0 })?;
    let dur = span(Duration::from_millis(1400));
    for prop in [h!("Scale.X"), h!("Scale.Y")] {
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, 0.96)?;
        a.InsertKeyFrameWithEasingFunction(0.5, 1.05, &sine)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 0.96, &sine)?;
        a.SetDuration(dur)?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        v.StartAnimation(prop, &a)?;
    }
    let op = c.CreateScalarKeyFrameAnimation()?;
    op.InsertKeyFrame(0.0, 0.65)?;
    op.InsertKeyFrameWithEasingFunction(0.5, 1.0, &sine)?;
    op.InsertKeyFrameWithEasingFunction(1.0, 0.65, &sine)?;
    op.SetDuration(dur)?;
    op.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
    v.StartAnimation(h!("Opacity"), &op)
}

/// Butter-smooth notification card vanish animation for single dismiss (`delay_ms = 0`) and
/// staggered `Clear all` (`delay_ms = index * 22`): shrinks `1.0 -> 0.86`, drifts gently
/// `+14 DIP X / -6 DIP Y` (scaled by `scale_dpi` via `card_vanish_scaled` or `1.0` default),
/// and fades `1.0 -> 0.0` over `~190 ms` on `motion.retreat()`.
/// Returns total duration (`delay + vanish`) so callers know exactly when to remove & release the `Layer`.
pub fn card_vanish(v: &Visual, delay_ms: u64, motion: Motion) -> Result<Duration> {
    card_vanish_scaled(v, delay_ms, 1.0, motion)
}

/// DPI-aware variant of `card_vanish` scaling the `+14 DIP X / -6 DIP Y` drift by `scale_dpi`.
pub fn card_vanish_scaled(v: &Visual, delay_ms: u64, scale_dpi: f32, motion: Motion) -> Result<Duration> {
    if motion.reduced {
        fade(v, None, 0.0, Duration::ZERO, Duration::ZERO)?;
        return Ok(Duration::ZERO);
    }
    let k = scale_dpi.clamp(1.0, 3.0);
    let delay = Duration::from_millis(delay_ms);
    let dur = Duration::from_millis(190);
    let sp = motion.retreat();
    scale(v, None, 0.86, sp, delay)?;
    go(v, h!("Offset.X"), None, 14.0 * k, sp, delay)?;
    go(v, h!("Offset.Y"), None, -6.0 * k, sp, delay)?;
    fade(v, None, 0.0, dur, delay)?;
    Ok(delay + dur)
}

/// Springy cascade deploy for expanding child cards of a stacked notification group out from
/// behind the group lead card (`Offset.Y: from_dy -> 0`, `Scale: 0.92 -> 1.0`, `Opacity: 0 -> 1`,
/// staggered `24 ms` per child capped at `140 ms`). Runs 100% on Windows DirectComposition GPU.
pub fn stack_deploy(v: &Visual, from_dy: f32, index: usize, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
    let Some(s) = spring else {
        crate::glass::put(v, h!("Offset.Y"), 0.0)?;
        scale(v, None, 1.0, None, Duration::ZERO)?;
        return fade(v, None, 1.0, Duration::ZERO, Duration::ZERO);
    };
    let delay = Duration::from_millis((index as u64 * 24).min(140));
    let dur = fade_time.max(Duration::from_millis(95));
    fade(v, Some(0.0), 1.0, dur, delay)?;
    if from_dy.abs() > 0.01 {
        go(v, h!("Offset.Y"), Some(from_dy), 0.0, Some(s), delay)?;
    }
    scale(v, Some(0.92), 1.0, Some(s), delay)
}

/// Smooth reverse fan-in collapse for child notification cards tucking back up under their lead
/// card (`Scale: 1.0 -> 0.90`, `Offset.Y: 0 -> to_dy`, `Opacity: 1 -> 0`, `16 ms` reverse stagger
/// capped at `96 ms`, `165 ms` duration). Returns total duration (`delay + collapse`) for
/// deterministic `Layer::release()` cleanup.
pub fn stack_collapse(v: &Visual, to_dy: f32, index: usize, motion: Motion) -> Result<Duration> {
    if motion.reduced {
        fade(v, None, 0.0, Duration::ZERO, Duration::ZERO)?;
        return Ok(Duration::ZERO);
    }
    let delay = Duration::from_millis((index as u64 * 16).min(96));
    let dur = Duration::from_millis(165);
    let sp = motion.retreat();
    scale(v, None, 0.90, sp, delay)?;
    if to_dy.abs() > 0.01 {
        go(v, h!("Offset.Y"), None, to_dy, sp, delay)?;
    }
    fade(v, None, 0.0, dur, delay)?;
    Ok(delay + dur)
}

/// Pure in-place staggered pop-in for Timer preset pills (`5 / 15 / 25 / 50 min`): springs
/// `Scale 0.88 -> 1.0` and `Opacity 0 -> 1` with `22 ms` stagger per pill and **ZERO X/Y offset
/// drift** so presets appear crisply right in place inside the expanded Timer column.
pub fn preset_pop_in(v: &Visual, index: usize, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
    let Some(s) = spring else {
        scale(v, None, 1.0, None, Duration::ZERO)?;
        return fade(v, None, 1.0, Duration::ZERO, Duration::ZERO);
    };
    let delay = Duration::from_millis((index as u64 * 22).min(110));
    let dur = fade_time.max(Duration::from_millis(90));
    fade(v, Some(0.0), 1.0, dur, delay)?;
    scale(v, Some(0.88), 1.0, Some(s), delay)
}

/// Bouncy green check celebration pop for uninstall completion (`Scale 0.45 -> 1.0`,
/// `-16° -> 0°` rotation spring, crisp `110 ms` opacity snap). Runs 100% on GPU.
pub fn success_check_pop(v: &Visual, spring: Option<Spring>) -> Result<()> {
    let Some(s) = spring else {
        scale(v, None, 1.0, None, Duration::ZERO)?;
        crate::glass::put(v, h!("RotationAngleInDegrees"), 0.0)?;
        return fade(v, None, 1.0, Duration::ZERO, Duration::ZERO);
    };
    fade(v, Some(0.0), 1.0, Duration::from_millis(110), Duration::ZERO)?;
    go(v, h!("RotationAngleInDegrees"), Some(-16.0), 0.0, Some(s), Duration::ZERO)?;
    scale(v, Some(0.45), 1.0, Some(s), Duration::ZERO)
}

/// Deterministic fast hash (`0.0..1.0`) for organic, repeatable Thanos dust particle motion.
#[inline]
fn dust_hash(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00ff_ffff) as f32 / 16_777_216.0
}

/// Owned zero-CPU GPU Thanos pixel-dust disintegration animation.
///
/// Consumes a departing notification card's ALREADY-painted `Layer` (zero extra D2D surfaces,
/// zero CPU readback, zero frame loops) and turns its exact live pixels into dissolving pixel
/// dust:
/// 1. The base card sweeps cleanly away left-to-right via GPU `InsetClip` (`LeftInset: 0 -> w`
///    over `~230 ms`), erasing right behind the pixel-dissolve wave front.
/// 2. Up to `density` crisp `NearestNeighbor` pixel-fleck `SpriteVisual`s sharing the SAME
///    `CompositionDrawingSurface` detach right as the wave crosses each column, drifting smoothly
///    upward-right (`+28..+82 px` X, `-18..-64 px` Y), tumbling gently (`-35°..+35°`), shrinking
///    (`1.0 -> 0.22`), and fading out beautifully (`1.0 -> 0.0`) over `~360–440 ms`.
///
/// Dropping or calling `release()` removes all child visuals and releases the backing `Layer`
/// deterministically (`< 20 MB` RAM discipline).
pub struct DustVanish {
    pub visual: ContainerVisual,
    layer: Option<crate::gfx::Layer>,
    particles: usize,
}

impl DustVanish {
    /// Number of genuine-pixel dust flecks emitted for this disintegration.
    pub fn particle_count(&self) -> usize {
        self.particles
    }

    /// Release all child dust visuals and the backing `Layer` immediately.
    pub fn release(&mut self) {
        if let Ok(kids) = self.visual.Children() {
            let _ = kids.RemoveAll();
        }
        if let Some(l) = self.layer.take() {
            l.release();
        }
    }
}

impl Drop for DustVanish {
    fn drop(&mut self) {
        self.release();
    }
}

/// Turn a departing notification card `layer` into genuine-pixel Thanos dust right at `rect_px`
/// (physical pixels in its host container).
///
/// - `delay_ms`: stagger offset (e.g. `index * 55` ms on `Clear all`).
/// - `density`: desired fleck count (`0` uses default `54`, clamped `0..=96`; callers clearing many
///   cards at once can pass `48` for 1–2 cards and `28` for 3–5 cards).
/// - Returns `(DustVanish, total_duration)` so the caller can remove & release it cleanly once
///   `total_duration` elapses (`Duration::ZERO` with `0` particles when `motion.reduced`).
pub fn thanos_vanish(
    gfx: &Rc<Gfx>,
    layer: crate::gfx::Layer,
    rect_px: Rect,
    scale_dpi: f32,
    delay_ms: u64,
    density: usize,
    motion: Motion,
) -> Result<(DustVanish, Duration)> {
    let c = &gfx.compositor;
    let visual = c.CreateContainerVisual()?;
    visual.SetOffset(Vector3 { X: rect_px.x, Y: rect_px.y, Z: 0.0 })?;
    let w = rect_px.w.max(1.0);
    let h = rect_px.h.max(1.0);
    visual.SetSize(Vector2 { X: w, Y: h })?;

    if motion.reduced {
        visual.SetOpacity(0.0)?;
        layer.release();
        return Ok((DustVanish { visual, layer: None, particles: 0 }, Duration::ZERO));
    }

    let k = scale_dpi.clamp(1.0, 3.0);
    let Some(surface) = layer.surface() else {
        // Unpainted layer fallback: clean fast card vanish without particles.
        let v: Visual = layer.visual.cast()?;
        let dur = card_vanish_scaled(&v, delay_ms, k, motion)?;
        visual.Children()?.InsertAtTop(&layer.visual)?;
        return Ok((DustVanish { visual, layer: Some(layer), particles: 0 }, dur));
    };

    let (surf_w, surf_h) = layer.pixel_size();
    let sw = (surf_w.max(1) as f32).min(w);
    let sh = (surf_h.max(1) as f32).min(h);

    // 1. Base card visual: sweeps away smoothly left-to-right behind the dust wave front.
    let base_delay = Duration::from_millis(delay_ms);
    let wipe_ms = match motion.style {
        lumo_motion::Style::Calm => 200u64,
        lumo_motion::Style::Fluid => 230u64,
        lumo_motion::Style::Springy => 240u64,
    };
    let wipe_dur = Duration::from_millis(wipe_ms);
    let wipe_clip = c.CreateInsetClip()?;
    layer.visual.SetOffset(Vector3::default())?;
    layer.visual.SetSize(Vector2 { X: w, Y: h })?;
    layer.visual.SetClip(&wipe_clip)?;
    let wipe_ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.30, Y: 0.0 }, Vector2 { X: 0.72, Y: 1.0 })?;
    let wipe_anim = c.CreateScalarKeyFrameAnimation()?;
    wipe_anim.InsertKeyFrame(0.0, 0.0)?;
    wipe_anim.InsertKeyFrameWithEasingFunction(1.0, w, &wipe_ease)?;
    wipe_anim.SetDuration(span(wipe_dur))?;
    if !base_delay.is_zero() {
        wipe_anim.SetDelayTime(span(base_delay))?;
        wipe_anim.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    wipe_clip.StartAnimation(h!("LeftInset"), &wipe_anim)?;
    // Slight opacity fade right at the tail of the wipe so no 1px sliver lingers.
    let base_op = c.CreateScalarKeyFrameAnimation()?;
    base_op.InsertKeyFrame(0.0, 1.0)?;
    base_op.InsertKeyFrame(0.76, 0.94)?;
    base_op.InsertKeyFrame(1.0, 0.0)?;
    base_op.SetDuration(span(wipe_dur))?;
    if !base_delay.is_zero() {
        base_op.SetDelayTime(span(base_delay))?;
        base_op.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    layer.visual.StartAnimation(h!("Opacity"), &base_op)?;
    visual.Children()?.InsertAtTop(&layer.visual)?;

    // 2. Genuine-pixel micro-dust flecks sharing the exact SAME `CompositionDrawingSurface`!
    let target_count = if density == 0 { 54 } else { density.min(96) };
    let aspect = (w / h.max(1.0)).clamp(1.2, 8.0);
    let rows = ((target_count as f32 / aspect).sqrt().round() as usize).clamp(3, 6);
    let cols = (target_count / rows).clamp(6, 20);
    let total_particles = rows * cols;
    let cell_w = w / cols as f32;
    let cell_h = h / rows as f32;
    let sx_ratio = sw / w;
    let sy_ratio = sh / h;

    let drift_ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.16, Y: 0.88 }, Vector2 { X: 0.34, Y: 1.0 })?;
    let fade_ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.38, Y: 0.0 }, Vector2 { X: 0.86, Y: 1.0 })?;
    let kids = visual.Children()?;
    let mut max_end_ms = delay_ms + wipe_ms;

    for row in 0..rows {
        for col in 0..cols {
            let idx = (row * cols + col) as u32;
            let h1 = dust_hash(idx.wrapping_mul(2654435761) ^ 0x9e37_79b9);
            let h2 = dust_hash(idx.wrapping_mul(2246822519) ^ 0x85eb_ca6b);
            let h3 = dust_hash(idx.wrapping_mul(3266489917) ^ 0xc2b2_ae35);
            let h4 = dust_hash(idx.wrapping_mul(668265263) ^ 0x27d4_eb2f);

            // Crisp square pixel-fleck (~5.5–9.5 px scaled by DPI), seeded right inside its cell.
            let fleck = ((5.5 + h1 * 4.0) * k).round().clamp(4.0, cell_w.min(cell_h).max(5.0));
            let px_x = (col as f32 * cell_w + (cell_w - fleck).max(0.0) * (0.15 + h2 * 0.70)).clamp(0.0, (w - fleck).max(0.0));
            let px_y = (row as f32 * cell_h + (cell_h - fleck).max(0.0) * (0.15 + h3 * 0.70)).clamp(0.0, (h - fleck).max(0.0));

            let brush = c.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.0)?;
            brush.SetVerticalAlignmentRatio(0.0)?;
            brush.SetBitmapInterpolationMode(CompositionBitmapInterpolationMode::NearestNeighbor)?;
            // Sample the exact pixel slice of the notification sitting at `(px_x, px_y)`!
            brush.SetOffset(Vector2 { X: -(px_x * sx_ratio).round(), Y: -(px_y * sy_ratio).round() })?;

            let dot = c.CreateSpriteVisual()?;
            dot.SetSize(Vector2 { X: fleck, Y: fleck })?;
            dot.SetCenterPoint(Vector3 { X: fleck * 0.5, Y: fleck * 0.5, Z: 0.0 })?;
            dot.SetOffset(Vector3 { X: px_x, Y: px_y, Z: 0.0 })?;
            dot.SetOpacity(0.0)?;
            dot.SetBrush(&brush)?;

            // Detach right as the dissolve wave reaches this column + subtle organic jitter.
            let col_frac = (px_x / w).clamp(0.0, 1.0);
            let p_delay_ms = delay_ms + (col_frac * 180.0) as u64 + (h4 * 40.0) as u64;
            let p_dur_ms = 360 + (h2 * 80.0) as u64;
            max_end_ms = max_end_ms.max(p_delay_ms + p_dur_ms);
            let p_delay = span(Duration::from_millis(p_delay_ms));
            let p_dur = span(Duration::from_millis(p_dur_ms));

            // Drift gently upward-right on a poetic breeze (`+28..+82 px` X, `-18..-64 px` Y).
            let dx = (28.0 + h1 * 54.0) * k;
            let dy = -(18.0 + h3 * 46.0) * k;
            let rot = (h4 - 0.5) * 70.0;

            let ax = c.CreateScalarKeyFrameAnimation()?;
            ax.InsertKeyFrame(0.0, px_x)?;
            ax.InsertKeyFrameWithEasingFunction(1.0, px_x + dx, &drift_ease)?;
            ax.SetDuration(p_dur)?;
            ax.SetDelayTime(p_delay)?;
            ax.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            dot.StartAnimation(h!("Offset.X"), &ax)?;

            let ay = c.CreateScalarKeyFrameAnimation()?;
            ay.InsertKeyFrame(0.0, px_y)?;
            ay.InsertKeyFrameWithEasingFunction(1.0, px_y + dy, &drift_ease)?;
            ay.SetDuration(p_dur)?;
            ay.SetDelayTime(p_delay)?;
            ay.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            dot.StartAnimation(h!("Offset.Y"), &ay)?;

            let ar = c.CreateScalarKeyFrameAnimation()?;
            ar.InsertKeyFrame(0.0, 0.0)?;
            ar.InsertKeyFrameWithEasingFunction(1.0, rot, &drift_ease)?;
            ar.SetDuration(p_dur)?;
            ar.SetDelayTime(p_delay)?;
            ar.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            dot.StartAnimation(h!("RotationAngleInDegrees"), &ar)?;

            for prop in [h!("Scale.X"), h!("Scale.Y")] {
                let sc = c.CreateScalarKeyFrameAnimation()?;
                sc.InsertKeyFrame(0.0, 1.0)?;
                sc.InsertKeyFrameWithEasingFunction(1.0, 0.22, &fade_ease)?;
                sc.SetDuration(p_dur)?;
                sc.SetDelayTime(p_delay)?;
                sc.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
                dot.StartAnimation(prop, &sc)?;
            }

            // Stay invisible until wave hits (`SetInitialValueBeforeDelay` on `0.0`), pop crisp
            // onto screen as the card erodes underneath, then dissolve smoothly to `0.0`.
            let op = c.CreateScalarKeyFrameAnimation()?;
            op.InsertKeyFrame(0.0, 0.0)?;
            op.InsertKeyFrame(0.06, 1.0)?;
            op.InsertKeyFrame(0.28, 0.96)?;
            op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &fade_ease)?;
            op.SetDuration(p_dur)?;
            op.SetDelayTime(p_delay)?;
            op.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            dot.StartAnimation(h!("Opacity"), &op)?;

            kids.InsertAtTop(&dot)?;
        }
    }

    Ok((
        DustVanish { visual, layer: Some(layer), particles: total_particles },
        Duration::from_millis(max_end_ms),
    ))
}

/// Visual payload painted inside a curved `ClipDrop` copy droplet pill.
#[derive(Clone, Copy)]
pub enum ClipDropKind<'a> {
    /// Crisp rounded clipboard glyph (`g::CLIPBOARD`) on matte obsidian/porcelain glass.
    Text,
    /// Small rounded thumbnail preview of a copied image.
    Image(&'a Bitmap),
    /// Crisp color swatch dot for a copied hex/RGB color value.
    Swatch(Color),
    /// File/link droplet using a specific Coolicons glyph.
    Glyph(char),
}

/// Owned GPU-composited curved clipboard copy-droplet flight animation.
///
/// Launches a sleek miniature glass pill (`~42 DIP`) from the exact desktop point `(from_x, from_y)`
/// where the user pressed Ctrl+C, hops gently upward along a natural parabolic arc, and plunges
/// cleanly into `(to_x, to_y)` on the receiving bar island (`Scale 0.45 -> 1.08 -> 0.28`,
/// `Opacity 0 -> 1 -> 1 -> 0` over `time` ~460ms). Deterministic `Layer::release()` on `release()`
/// and `Drop` preserves `< 20 MB` RAM discipline.
pub struct ClipDrop {
    pub visual: ContainerVisual,
    layer: Option<crate::gfx::Layer>,
}

impl ClipDrop {
    /// Start a curved copy-droplet flight from `(from_x, from_y)` to `(to_x, to_y)` in overlay
    /// physical pixels (`scale_dpi` = overlay DPI scale, e.g. `1.0`..`2.0`).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gfx: &Rc<Gfx>,
        from: (f32, f32),
        to: (f32, f32),
        scale_dpi: f32,
        bg: Color,
        fg: Color,
        accent: Color,
        kind: ClipDropKind<'_>,
        spring: Option<Spring>,
        time: Duration,
    ) -> Result<ClipDrop> {
        let c = &gfx.compositor;
        let k = scale_dpi.clamp(1.0, 3.0);
        let pill_dip = match kind {
            ClipDropKind::Image(_) => 48.0,
            _ => 42.0,
        };
        let pill_px = (pill_dip * k).round();

        let layer = gfx.layer()?;
        layer.paint(pill_dip, pill_dip, k, |p| {
            let a = p.area();
            let rad = (pill_dip * 0.36).clamp(10.0, 18.0);
            p.fill(a, rad, bg.alpha(0.96));
            p.stroke(a, rad, 1.35, accent.alpha(0.75));
            match kind {
                ClipDropKind::Text => {
                    p.icon(crate::icons::glyph::CLIPBOARD, a.inset(8.0, 8.0), 20.0, fg);
                }
                ClipDropKind::Image(bmp) => {
                    p.image(bmp, a.inset(4.0, 4.0), (rad - 3.0).max(4.0), 1.0);
                }
                ClipDropKind::Swatch(col) => {
                    p.circle(a.cx(), a.cy(), pill_dip * 0.28, col);
                    p.arc(a.cx(), a.cy(), pill_dip * 0.28, 1.2, 0.0, 1.0, Color::WHITE.alpha(0.35));
                }
                ClipDropKind::Glyph(ch) => {
                    p.icon(ch, a.inset(8.0, 8.0), 20.0, fg);
                }
            }
        })?;
        layer.stretch()?;
        layer.visual.SetSize(Vector2 { X: pill_px, Y: pill_px })?;

        let card = c.CreateContainerVisual()?;
        card.SetSize(Vector2 { X: pill_px, Y: pill_px })?;
        card.SetCenterPoint(Vector3 { X: pill_px * 0.5, Y: pill_px * 0.5, Z: 0.0 })?;
        card.Children()?.InsertAtTop(&layer.visual)?;

        // Subtle shadow (zero extra texture allocation).
        let shadow_vis = c.CreateSpriteVisual()?;
        let shadow = c.CreateDropShadow()?;
        shadow.SetBlurRadius(14.0 * k)?;
        shadow.SetOffset(Vector3 { X: 0.0, Y: 5.0 * k, Z: 0.0 })?;
        shadow.SetOpacity(0.30)?;
        shadow_vis.SetOffset(Vector3 { X: 3.0, Y: 3.0, Z: 0.0 })?;
        shadow_vis.SetSize(Vector2 { X: (pill_px - 6.0).max(1.0), Y: (pill_px - 6.0).max(1.0) })?;
        shadow_vis.SetShadow(&shadow)?;
        card.Children()?.InsertAtBottom(&shadow_vis)?;

        let v = c.CreateContainerVisual()?;
        v.Children()?.InsertAtTop(&card)?;

        let sx = from.0 - pill_px * 0.5;
        let sy = from.1 - pill_px * 0.5;
        let ex = to.0 - pill_px * 0.5;
        let ey = to.1 - pill_px * 0.5;

        if time.is_zero() {
            card.SetOffset(Vector3 { X: ex, Y: ey, Z: 0.0 })?;
            v.SetOpacity(0.0)?;
            return Ok(ClipDrop { visual: v, layer: Some(layer) });
        }

        let ease = |a: (f32, f32), b: (f32, f32)| c.CreateCubicBezierEasingFunction(Vector2 { X: a.0, Y: a.1 }, Vector2 { X: b.0, Y: b.1 });
        let dur = span(time);

        // X axis: smooth spring or silky S-curve glide from copy origin to target island.
        if let Some(sp) = spring {
            let glide_x = Spring::new((sp.omega * 0.62).clamp(11.0, 17.0), sp.zeta.max(0.86));
            go(&card, h!("Offset.X"), Some(sx), ex, Some(glide_x), Duration::ZERO)?;
        } else {
            let x_ease = ease((0.36, 0.0), (0.24, 1.0))?;
            let ax = c.CreateScalarKeyFrameAnimation()?;
            ax.InsertKeyFrame(0.0, sx)?;
            ax.InsertKeyFrameWithEasingFunction(1.0, ex, &x_ease)?;
            ax.SetDuration(dur)?;
            card.StartAnimation(h!("Offset.X"), &ax)?;
        }

        // Y axis: natural parabolic arc — hops gently up away from destination then plunges into it!
        let going_down = ey >= sy;
        let lift = (42.0 * k).min((sx - ex).hypot(sy - ey) * 0.24 + 22.0 * k);
        let apex_y = if going_down { sy - lift } else { sy + lift * 0.75 };
        let hop_ease = ease((0.20, 0.92), (0.42, 1.0))?;
        let drop_ease = ease((0.46, 0.0), (0.82, 0.54))?;
        let ay = c.CreateScalarKeyFrameAnimation()?;
        ay.InsertKeyFrame(0.0, sy)?;
        ay.InsertKeyFrameWithEasingFunction(0.30, apex_y, &hop_ease)?;
        ay.InsertKeyFrameWithEasingFunction(1.0, ey, &drop_ease)?;
        ay.SetDuration(dur)?;
        card.StartAnimation(h!("Offset.Y"), &ay)?;

        // Scale: pop out (`0.45 -> 1.08`) at apex, then tuck cleanly (`-> 0.28`) into the island.
        let pop_ease = ease((0.18, 0.96), (0.34, 1.0))?;
        let tuck_ease = ease((0.48, 0.0), (0.86, 0.56))?;
        for prop in [h!("Scale.X"), h!("Scale.Y")] {
            let sc = c.CreateScalarKeyFrameAnimation()?;
            sc.InsertKeyFrame(0.0, 0.45)?;
            sc.InsertKeyFrameWithEasingFunction(0.28, 1.08, &pop_ease)?;
            sc.InsertKeyFrameWithEasingFunction(1.0, 0.28, &tuck_ease)?;
            sc.SetDuration(dur)?;
            card.StartAnimation(prop, &sc)?;
        }

        // Opacity: crisp pop-in (0 -> 1 by 18%), stay solid through the dive (until 82%), tuck out.
        let op = c.CreateScalarKeyFrameAnimation()?;
        op.InsertKeyFrame(0.0, 0.0)?;
        op.InsertKeyFrameWithEasingFunction(0.18, 1.0, &pop_ease)?;
        op.InsertKeyFrame(0.82, 1.0)?;
        op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &tuck_ease)?;
        op.SetDuration(dur)?;
        v.StartAnimation(h!("Opacity"), &op)?;

        Ok(ClipDrop { visual: v, layer: Some(layer) })
    }

    /// Release the Direct2D droplet surface immediately so transient RAM drops back to 0.
    pub fn release(&mut self) {
        if let Some(l) = self.layer.take() {
            l.release();
        }
    }
}

impl Drop for ClipDrop {
    fn drop(&mut self) {
        self.release();
    }
}
