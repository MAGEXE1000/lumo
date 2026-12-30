//! Springs that can be interrupted at any moment without a jump, and the motion
//! tokens the shell is built from. No OS code.

use std::time::{Duration, Instant};

/// A mass-1 spring. `omega` is the undamped angular frequency in rad/s, `zeta` the damping ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub omega: f32,
    pub zeta: f32,
}

impl Spring {
    pub const fn new(omega: f32, zeta: f32) -> Self {
        Self { omega, zeta }
    }

    /// What Windows calls the period of a spring animation. Despite the name it is not the time of
    /// one oscillation but the inverse of the angular frequency (measured, not documented).
    pub fn period(&self) -> Duration {
        Duration::from_secs_f32(1.0 / self.omega)
    }

    /// Position and velocity `t` seconds after starting at `x0` with velocity `v0`.
    pub fn sample(&self, x0: f32, v0: f32, target: f32, t: f32) -> (f32, f32) {
        let (w, z, d) = (self.omega, self.zeta, x0 - target);
        if t <= 0.0 {
            return (x0, v0);
        }
        if (z - 1.0).abs() < 1e-3 {
            let c = v0 + w * d;
            let e = (-w * t).exp();
            return (target + (d + c * t) * e, (c - w * (d + c * t)) * e);
        }
        if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * t).exp();
            let b = (v0 + z * w * d) / wd;
            let (s, c) = (wd * t).sin_cos();
            let x = e * (d * c + b * s);
            let v = -z * w * x + e * wd * (b * c - d * s);
            return (target + x, v);
        }
        let q = w * (z * z - 1.0).sqrt();
        let (r1, r2) = (-z * w + q, -z * w - q);
        let c2 = (v0 - r1 * d) / (r2 - r1);
        let c1 = d - c2;
        let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
        (target + c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
    }

    /// Time until the envelope is within `eps` of the travelled distance.
    pub fn settle(&self, eps: f32) -> f32 {
        let decay = if self.zeta <= 1.0 { self.zeta * self.omega } else { self.omega * (self.zeta - (self.zeta * self.zeta - 1.0).sqrt()) };
        -eps.ln() / decay
    }

    pub fn overshoot(&self) -> f32 {
        if self.zeta >= 1.0 {
            0.0
        } else {
            (-self.zeta * std::f32::consts::PI / (1.0 - self.zeta * self.zeta).sqrt()).exp()
        }
    }
}

/// A value on a spring. Mirrors what the compositor runs, so a new target can start
/// from the exact position and velocity on screen.
#[derive(Clone, Copy, Debug)]
pub struct Animated {
    pub spring: Spring,
    from: f32,
    velocity: f32,
    target: f32,
    start: Instant,
    instant: bool,
}

impl Animated {
    pub fn new(value: f32) -> Self {
        Self { spring: Spring::new(15.0, 1.0), from: value, velocity: 0.0, target: value, start: Instant::now(), instant: true }
    }
    pub fn target(&self) -> f32 {
        self.target
    }
    pub fn at(&self, now: Instant) -> (f32, f32) {
        if self.instant {
            return (self.target, 0.0);
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        if t > self.spring.settle(0.0005) {
            return (self.target, 0.0);
        }
        self.spring.sample(self.from, self.velocity, self.target, t)
    }
    pub fn value(&self, now: Instant) -> f32 {
        self.at(now).0
    }
    /// How long until it is within `eps` of its target and stays there.
    pub fn left(&self, now: Instant, eps: f32) -> Duration {
        if self.settled(now) {
            return Duration::ZERO;
        }
        let gone = now.saturating_duration_since(self.start).as_secs_f32();
        const STEP: f32 = 0.004;
        let steps = ((self.spring.settle(0.0005) - gone) / STEP).max(0.0) as u32;
        let far = |i: &u32| (self.spring.sample(self.from, self.velocity, self.target, gone + *i as f32 * STEP).0 - self.target).abs() > eps;
        (0..=steps).rev().find(far).map_or(Duration::ZERO, |i| Duration::from_secs_f32((i + 1) as f32 * STEP))
    }
    pub fn settled(&self, now: Instant) -> bool {
        self.instant || now.saturating_duration_since(self.start).as_secs_f32() > self.spring.settle(0.0005)
    }
    pub fn set(&mut self, value: f32) {
        *self = Self { target: value, from: value, velocity: 0.0, instant: true, ..*self };
    }
    /// Head for `target`, keeping position and velocity. Returns the starting velocity.
    pub fn go(&mut self, now: Instant, target: f32, spring: Option<Spring>) -> f32 {
        let Some(spring) = spring else {
            self.set(target);
            return 0.0;
        };
        let (x, v) = self.at(now);
        *self = Self { spring, from: x, velocity: v, target, start: now, instant: (x - target).abs() < 1e-4 && v.abs() < 1e-3 };
        v
    }
}

/// Smooth inertial wheel scroll state that interpolates smoothly across rapid wheel ticks and
/// preserves the user's exact scroll target across background data refreshes (no jumps/resets).
#[derive(Clone, Copy, Debug)]
pub struct ScrollSpring {
    pos: Animated,
    max: f32,
}

impl ScrollSpring {
    pub fn new(initial: f32, max: f32) -> Self {
        let max = max.max(0.0);
        Self { pos: Animated::new(initial.clamp(0.0, max)), max }
    }
    pub fn target(&self) -> f32 {
        self.pos.target()
    }
    pub fn max(&self) -> f32 {
        self.max
    }
    pub fn value(&self, now: Instant) -> f32 {
        self.pos.value(now).clamp(0.0, self.max)
    }
    pub fn settled(&self, now: Instant) -> bool {
        self.pos.settled(now)
    }
    /// Add a wheel delta (positive = scroll down) on `spring`, accumulating smoothly from target.
    pub fn wheel(&mut self, now: Instant, delta: f32, spring: Option<Spring>) -> f32 {
        let next = (self.pos.target() + delta).clamp(0.0, self.max);
        self.pos.go(now, next, spring);
        next
    }
    /// Jump or spring directly to `to`.
    pub fn go(&mut self, now: Instant, to: f32, spring: Option<Spring>) -> f32 {
        let next = to.clamp(0.0, self.max);
        self.pos.go(now, next, spring);
        next
    }
    /// Update content scroll limit after a background data refresh WITHOUT jumping or resetting
    /// the current scroll position unless the new content is shorter than the current target.
    pub fn preserve_bounds(&mut self, now: Instant, new_max: f32, spring: Option<Spring>) -> f32 {
        let new_max = new_max.max(0.0);
        self.max = new_max;
        let clamped = self.pos.target().clamp(0.0, new_max);
        if (clamped - self.pos.target()).abs() > 0.5 {
            self.pos.go(now, clamped, spring);
        }
        clamped
    }
}

/// Smooth silky ease-out interpolation for Memory & Storage circular progress rings
/// (`0.0 -> target` over `Motion::ring_load()`), returning `to` immediately when `total` is zero.
pub fn ring_fill(from: f32, to: f32, elapsed: Duration, total: Duration) -> f32 {
    if total.is_zero() || elapsed >= total {
        return to;
    }
    let t = (elapsed.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - t).powf(3.2);
    from + (to - from) * eased
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Fluid,
    Springy,
    Calm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Speed {
    Relaxed,
    #[default]
    Normal,
    Snappy,
}

/// Every duration and spring in the shell comes from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Motion {
    pub style: Style,
    pub speed: Speed,
    /// Windows' "Animation effects" is off: everything arrives at once.
    pub reduced: bool,
}

impl Motion {
    fn k(&self) -> f32 {
        match self.speed {
            Speed::Relaxed => 0.72,
            Speed::Normal => 1.0,
            Speed::Snappy => 1.4,
        }
    }
    fn spring(&self, omega: f32, zeta: f32) -> Option<Spring> {
        if self.reduced {
            return None;
        }
        let zeta = if self.style == Style::Calm { 1.0 } else { zeta };
        Some(Spring::new(omega * self.k(), zeta))
    }
    fn time(&self, ms: f32) -> Duration {
        if self.reduced {
            Duration::ZERO
        } else {
            Duration::from_secs_f32(ms / 1000.0 / self.k())
        }
    }
    /// The pill growing into a panel, an island opening — poised with a silky Smooth bounce.
    /// Tuned 10% calmer than aggressive snaps so every panel feels effortless and cohesive.
    pub fn panel(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(21.2, 0.78),
            Style::Springy => self.spring(17.6, 0.65),
            Style::Calm => self.spring(19.8, 1.0),
        }
    }
    /// Livelier bouncy arrival for corner notifications, live call/party banners, and OTP codes.
    pub fn notify(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(21.6, 0.68),
            Style::Springy => self.spring(18.0, 0.58),
            Style::Calm => self.spring(19.8, 1.0),
        }
    }
    /// Bouncy container height resize for Start search results and Volume mixer expansion/collapse.
    pub fn resize(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(21.4, 0.74),
            Style::Springy => self.spring(17.8, 0.62),
            Style::Calm => self.spring(20.0, 1.0),
        }
    }
    /// Shrinking back lands decisively without sloppy re-opening bounce.
    pub fn retreat(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(25.2, 0.92),
            Style::Springy => self.spring(20.7, 0.84),
            Style::Calm => self.spring(22.5, 1.0),
        }
    }
    /// Calm-bouncy spring for left-click and context menus opening from an anchor pill or cursor.
    pub fn menu_open(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(22.4, 0.76),
            Style::Springy => self.spring(19.0, 0.64),
            Style::Calm => self.spring(21.0, 1.0),
        }
    }
    /// Smooth reverse-morph exit spring for left-click and context menus tucking back into their anchor.
    pub fn menu_close(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(23.5, 0.90),
            Style::Springy => self.spring(20.2, 0.82),
            Style::Calm => self.spring(22.0, 1.0),
        }
    }
    /// Duration of a smooth left-click / context menu open transition.
    pub fn menu_in(&self) -> Duration {
        match self.style {
            Style::Calm => self.time(130.0),
            Style::Fluid => self.time(155.0),
            Style::Springy => self.time(165.0),
        }
    }
    /// Duration of a smooth left-click / context menu reverse-morph exit.
    pub fn menu_out(&self) -> Duration {
        match self.style {
            Style::Calm => self.time(135.0),
            Style::Fluid => self.time(175.0),
            Style::Springy => self.time(190.0),
        }
    }
    /// Crisp gliding indicator spring for Calendar day-strip pills and segmented tabs.
    /// Tuned silky-calm (`zeta = 0.84` in Fluid, ~0.77% subtle cushion, ~190ms settle) so the
    /// active segmented-control `TabPill` glides like butter without colliding into adjacent labels.
    pub fn tab_slide(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(26.0, 0.84),
            Style::Springy => self.spring(23.0, 0.74),
            Style::Calm => self.spring(25.0, 1.0),
        }
    }
    /// Alias for silky active segmented-tab & hover pill glides.
    pub fn hover(&self) -> Option<Spring> {
        self.tab_slide()
    }
    /// Critically damped inertial wheel scrolling spring (silky glide, zero overshoot bounce).
    pub fn scroll(&self) -> Option<Spring> {
        if self.reduced {
            None
        } else {
            self.spring(22.0, 1.0)
        }
    }
    /// Snappy-silky GPU-composited wheel & precision-touchpad scroll spring (`omega = 28.0, zeta = 0.96`).
    /// Feels immediate on 60–120Hz displays with silky inertia and zero jarring overshoot.
    pub fn wheel_scroll(&self) -> Option<Spring> {
        if self.reduced {
            None
        } else {
            match self.style {
                Style::Calm => self.spring(28.0, 1.0),
                Style::Fluid => self.spring(28.0, 0.96),
                Style::Springy => self.spring(26.5, 0.92),
            }
        }
    }
    /// Immediate micro-damped GPU spring for Volume & Brightness capsule sliders (`omega = 30.0, zeta = 0.94`).
    /// Works identically for 1:1 pointer dragging and keyboard / Fn-key step transitions.
    pub fn slider_glide(&self) -> Option<Spring> {
        if self.reduced {
            None
        } else {
            match self.style {
                Style::Calm => self.spring(30.0, 1.0),
                Style::Fluid => self.spring(30.0, 0.94),
                Style::Springy => self.spring(28.5, 0.90),
            }
        }
    }
    /// Silky overdamped/critically damped spring tuned for line-by-line synced lyrics auto-scroll
    /// (`omega = 18.5, zeta = 0.92`, zero jitter on every timestamp advance).
    pub fn lyrics_scroll(&self) -> Option<Spring> {
        if self.reduced {
            None
        } else {
            match self.style {
                Style::Calm => self.spring(18.5, 1.0),
                Style::Fluid => self.spring(18.5, 0.92),
                Style::Springy => self.spring(17.5, 0.86),
            }
        }
    }
    pub fn clip_drop(&self) -> Duration {
        match self.style {
            Style::Calm => self.time(340.0),
            Style::Fluid => self.time(460.0),
            Style::Springy => self.time(490.0),
        }
    }
    /// Crisp bouncy horizontal spring for left/right swipe transitions across Quick Settings tiles,
    /// Start pages, and Mail category tabs (`omega = 22.0, zeta = 0.74`).
    pub fn page_swipe(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(22.0, 0.74),
            Style::Springy => self.spring(19.0, 0.62),
            Style::Calm => self.spring(22.0, 1.0),
        }
    }
    /// Smooth bouncy collapse for dismissed notifications and disappearing mini-pills.
    pub fn collapse(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(25.2, 0.88),
            Style::Springy => self.spring(21.6, 0.80),
            Style::Calm => self.spring(23.4, 1.0),
        }
    }
    /// Duration of a juicy reverse-bounce corner collapse for dismissed or expired notifications.
    pub fn notify_out(&self) -> Duration {
        match self.style {
            Style::Calm => self.time(230.0),
            Style::Fluid => self.time(330.0),
            Style::Springy => self.time(355.0),
        }
    }
    /// Spring for Apple-style window open-from-icon and collapse-to-icon morph animations.
    /// Calmly damped (`zeta >= 0.92`) so windows glide effortlessly with zero dizzying overshoot.
    pub fn window_morph(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(20.5, 0.94),
            Style::Springy => self.spring(18.6, 0.86),
            Style::Calm => self.spring(21.0, 1.0),
        }
    }
    /// Duration of smooth Apple-style app window collapse-to-icon and open-from-icon animations.
    pub fn window_anim(&self) -> Duration {
        match self.style {
            Style::Calm => self.time(200.0),
            Style::Fluid => self.time(260.0),
            Style::Springy => self.time(280.0),
        }
    }
    /// Calm-bouncy entrance spring for Home cards, Start app tiles, Settings cards, and prompts
    /// bouncing smoothly up from the bottom (`dy = 14..22 px`, `scale 0.94 -> 1.0`).
    pub fn card_enter(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(20.8, 0.72),
            Style::Springy => self.spring(18.0, 0.60),
            Style::Calm => self.spring(20.8, 1.0),
        }
    }
    /// Crisp bouncy entrance spring for island headers, clocks, greetings, dates, headings & prompts.
    pub fn text_enter(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(21.6, 0.72),
            Style::Springy => self.spring(18.6, 0.62),
            Style::Calm => self.spring(21.6, 1.0),
        }
    }
    /// Stagger delay (`18–26 ms` per row/group, capped cleanly) for card & tile entrance choreography.
    pub fn card_stagger(&self, index: usize) -> Duration {
        let step = match self.style {
            Style::Calm => 14.0,
            Style::Fluid => 22.0,
            Style::Springy => 24.0,
        };
        self.time((index as f32 * step).min(220.0))
    }
    /// Silky ease-out duration (`420–520 ms`) for Memory & Storage circular progress rings sweeping
    /// smoothly from `0% -> live %` when Home opens.
    pub fn ring_load(&self) -> Duration {
        match self.style {
            Style::Calm => self.time(340.0),
            Style::Fluid => self.time(460.0),
            Style::Springy => self.time(500.0),
        }
    }
    /// Tactile smooth-bouncy spring for Timer / To-do cards growing wider/bigger on hover
    /// (`omega = 21.8, zeta = 0.72`).
    pub fn hover_grow(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(21.8, 0.72),
            Style::Springy => self.spring(18.8, 0.62),
            Style::Calm => self.spring(21.8, 1.0),
        }
    }
    /// Silky spring for expanding stacked notification groups out from behind their lead card
    /// (`omega = 22.5, zeta = 0.72` Fluid, `None` when reduced).
    pub fn stack_deploy(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(22.5, 0.72),
            Style::Springy => self.spring(19.4, 0.62),
            Style::Calm => self.spring(22.5, 1.0),
        }
    }
    /// Tactile spring for Start app drop-folder target bloom (`1.06×` scale + accent drop ring)
    /// when hovering a dragged app over another app or group.
    pub fn group_target(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(23.0, 0.70),
            Style::Springy => self.spring(20.0, 0.60),
            Style::Calm => self.spring(23.0, 1.0),
        }
    }
    /// Silky spring for Start group merge confirmation bounce and open-folder expansion.
    pub fn group_pop(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(21.5, 0.72),
            Style::Springy => self.spring(18.5, 0.60),
            Style::Calm => self.spring(21.5, 1.0),
        }
    }
    /// Selection rings, segmented pills, dragged things finding their place, list rows, preset expansion.
    pub fn follow(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(25.2, 0.80),
            Style::Springy => self.spring(20.7, 0.67),
            Style::Calm => self.spring(23.4, 1.0),
        }
    }
    /// Smooth pointer tracking for the bar app hover & wave/magnification lens.
    /// High-responsiveness, critically poised spring (`omega = 46.0, zeta = 0.94`) so scrubbing
    /// across taskbar icons tracks instantaneously with zero lag and zero sticky overshoot.
    pub fn lens_follow(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(46.0, 0.94),
            Style::Springy => self.spring(42.0, 0.84),
            Style::Calm => self.spring(46.0, 1.0),
        }
    }
    /// Universal gliding hover highlight `Frame` spring (`omega = 26.0, zeta = 0.80`) so hopping
    /// between buttons, cards, and tabs glides position, size, and corner radius effortlessly.
    pub fn hover_glide(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(26.0, 0.80),
            Style::Springy => self.spring(22.5, 0.68),
            Style::Calm => self.spring(26.0, 1.0),
        }
    }
    /// Leading edge of a liquid stretching highlight or pill.
    pub fn venom_lead(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(30.6, 0.82),
            Style::Springy => self.spring(28.8, 0.67),
            Style::Calm => self.spring(27.0, 1.0),
        }
    }
    /// Trailing edge of a liquid stretching highlight or pill.
    pub fn venom_trail(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(21.0, 0.80),
            Style::Springy => self.spring(16.8, 0.65),
            Style::Calm => self.spring(23.4, 1.0),
        }
    }
    /// Slightly lagged secondary axis spring for organic pill-to-panel morphing.
    pub fn morph_lag(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(18.9, 0.78),
            Style::Springy => self.spring(15.6, 0.65),
            Style::Calm => self.panel(),
        }
    }
    pub fn content_in(&self) -> Duration {
        self.time(145.0)
    }
    pub fn content_out(&self) -> Duration {
        self.time(90.0)
    }
    pub fn popover(&self) -> Duration {
        self.time(165.0)
    }
    /// Coming over the edge of the screen. `near` is 1 at the pointer and falls to 0 far from it:
    /// what is close swings slightly more, so the bar feels responsive without jiggle.
    pub fn emerge(&self, near: f32) -> Option<Spring> {
        let near = near.clamp(0.0, 1.0);
        match self.style {
            Style::Fluid => self.spring(21.6 + 2.4 * near, 0.80 - 0.07 * near),
            Style::Springy => self.spring(18.9 + 3.4 * near, 0.68 - 0.08 * near),
            Style::Calm => self.spring(21.6 + 2.4 * near, 1.0),
        }
    }
    /// Coordinated symmetrical center-out bar reveal spring. `dist_ratio` is `0.0` at the center
    /// of the bar and `1.0` at the outer edges, keeping all islands & icons moving as one calm wave.
    pub fn center_emerge(&self, dist_ratio: f32) -> Option<Spring> {
        let center_bias = 1.0 - dist_ratio.clamp(0.0, 1.0);
        match self.style {
            Style::Fluid => self.spring(21.4 + 1.4 * center_bias, 0.79 - 0.04 * center_bias),
            Style::Springy => self.spring(18.8 + 1.8 * center_bias, 0.67 - 0.05 * center_bias),
            Style::Calm => self.spring(21.4 + 1.4 * center_bias, 1.0),
        }
    }
    /// Tight symmetrical stagger radiating outward from the bar's center (`dist_from_center` in DIPs).
    pub fn center_wave(&self, dist_from_center: f32) -> Duration {
        self.time((dist_from_center.abs() / 16.0).clamp(0.0, 48.0))
    }
    /// Going back over it.
    pub fn sink(&self) -> Option<Spring> {
        if self.style == Style::Fluid {
            self.spring(25.2, 0.95)
        } else {
            self.spring(23.4, 1.0)
        }
    }
    /// When the wave that starts at the pointer gets `far` away from it.
    pub fn wave(&self, far: f32) -> Duration {
        self.time((far / 10.0).clamp(0.0, 85.0))
    }
    /// Something small that was let go, toggled, checked off, or has just appeared.
    pub fn bounce(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(25.2, 0.70),
            Style::Springy => self.spring(21.6, 0.56),
            Style::Calm => self.spring(23.4, 1.0),
        }
    }
    /// What hangs on the pointer swings back.
    pub fn swing(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(16.2, 0.75),
            Style::Springy => self.spring(13.5, 0.60),
            Style::Calm => self.spring(16.2, 1.0),
        }
    }
    /// One hop of an icon, from the ground to the ground.
    pub fn hop(&self) -> Duration {
        match self.style {
            Style::Calm => Duration::ZERO,
            Style::Fluid => self.time(470.0),
            Style::Springy => self.time(490.0),
        }
    }
    /// Light spreading from a click.
    pub fn bloom(&self) -> Duration {
        self.time(340.0)
    }
    /// A picture on its way across the screen; not at all for those who like it calm.
    pub fn flight(&self) -> Duration {
        if self.style == Style::Calm {
            Duration::ZERO
        } else {
            self.time(470.0)
        }
    }
    /// Hover and press feedback drawn by the app itself.
    pub fn feedback(&self) -> Option<Spring> {
        match self.style {
            Style::Fluid => self.spring(28.8, 0.79),
            Style::Springy => self.spring(25.2, 0.66),
            Style::Calm => self.spring(30.6, 1.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrives_and_overshoots_as_configured() {
        let s = Spring::new(15.0, 0.7);
        let peak = (0..2000).map(|i| s.sample(0.0, 0.0, 1.0, i as f32 / 1000.0).0).fold(0.0, f32::max);
        assert!((peak - 1.0 - s.overshoot()).abs() < 1e-3);
        assert!((s.sample(0.0, 0.0, 1.0, 3.0).0 - 1.0).abs() < 1e-4);
    }

    #[test]
    fn it_is_there_when_it_says_so() {
        let t0 = Instant::now();
        for z in [0.5, 0.78, 1.0, 1.6] {
            let mut a = Animated::new(0.0);
            assert_eq!(a.left(t0, 1.0), Duration::ZERO);
            a.go(t0, 300.0, Some(Spring::new(21.0, z)));
            let there = a.left(t0, 1.0);
            assert!((a.value(t0 + there - Duration::from_millis(4)) - 300.0).abs() > 1.0, "{z}: not sooner");
            for ms in (0..1000).step_by(5) {
                assert!((a.value(t0 + there + Duration::from_millis(ms)) - 300.0).abs() <= 1.0, "{z}: and it stays");
            }
            let later = a.left(t0 + there / 2, 1.0);
            assert!(later.abs_diff(there / 2) <= Duration::from_millis(5), "{z}: {later:?} of {there:?}");
        }
    }
    #[test]
    fn velocity_is_the_derivative() {
        for z in [0.5, 0.8, 1.0, 1.6] {
            let s = Spring::new(12.0, z);
            let h = 1e-3;
            for t in [0.05f32, 0.2, 0.5] {
                let d = (s.sample(3.0, -4.0, 8.0, t + h).0 - s.sample(3.0, -4.0, 8.0, t - h).0) / (2.0 * h);
                assert!((d - s.sample(3.0, -4.0, 8.0, t).1).abs() < 0.05, "zeta {z} t {t}");
            }
        }
    }

    #[test]
    fn interrupting_does_not_jump() {
        let t0 = Instant::now();
        let mut a = Animated::new(0.0);
        a.go(t0, 100.0, Some(Spring::new(15.0, 0.75)));
        let mid = t0 + Duration::from_millis(90);
        let (x, v) = a.at(mid);
        a.go(mid, 20.0, Some(Spring::new(19.0, 1.0)));
        let (x2, v2) = a.at(mid);
        assert!((x - x2).abs() < 1e-3 && (v - v2).abs() < 1e-2 && v > 0.0);
    }

    #[test]
    fn reduced_motion_is_instant() {
        let m = Motion { reduced: true, ..Default::default() };
        assert!(m.panel().is_none() && m.content_in().is_zero());
        let mut a = Animated::new(0.0);
        a.go(Instant::now(), 5.0, m.panel());
        assert_eq!(a.value(Instant::now()), 5.0);
    }

    #[test]
    fn the_wave_starts_at_the_pointer() {
        let m = Motion::default();
        assert!(m.wave(0.0).is_zero() && m.wave(-5.0).is_zero());
        assert!(m.wave(100.0) < m.wave(300.0) && m.wave(1e6) <= Duration::from_millis(121));
        assert!(m.emerge(1.0).unwrap().overshoot() > m.emerge(0.0).unwrap().overshoot());
    }

    #[test]
    fn calm_never_overshoots() {
        let m = Motion { style: Style::Calm, ..Default::default() };
        assert_eq!(m.panel().unwrap().overshoot(), 0.0);
        assert_eq!(m.notify().unwrap().overshoot(), 0.0);
        assert_eq!(m.resize().unwrap().overshoot(), 0.0);
        assert_eq!(m.menu_open().unwrap().overshoot(), 0.0);
        assert_eq!(m.menu_close().unwrap().overshoot(), 0.0);
        assert_eq!(m.tab_slide().unwrap().overshoot(), 0.0);
        assert_eq!(m.scroll().unwrap().overshoot(), 0.0);
        assert_eq!(m.wheel_scroll().unwrap().overshoot(), 0.0);
        assert_eq!(m.lyrics_scroll().unwrap().overshoot(), 0.0);
        assert_eq!(m.slider_glide().unwrap().overshoot(), 0.0);
        assert_eq!(m.page_swipe().unwrap().overshoot(), 0.0);
        assert_eq!(m.hover_glide().unwrap().overshoot(), 0.0);
        assert_eq!(m.window_morph().unwrap().overshoot(), 0.0);
        assert_eq!(m.card_enter().unwrap().overshoot(), 0.0);
        assert_eq!(m.text_enter().unwrap().overshoot(), 0.0);
        assert_eq!(m.hover_grow().unwrap().overshoot(), 0.0);
        assert_eq!(m.stack_deploy().unwrap().overshoot(), 0.0);
        assert_eq!(m.group_target().unwrap().overshoot(), 0.0);
        assert_eq!(m.group_pop().unwrap().overshoot(), 0.0);
        assert_eq!(m.collapse().unwrap().overshoot(), 0.0);
        assert_eq!(m.emerge(1.0).unwrap().overshoot(), 0.0);
        assert_eq!(m.center_emerge(0.0).unwrap().overshoot(), 0.0);
        assert_eq!(m.venom_lead().unwrap().overshoot(), 0.0);
        assert_eq!(m.venom_trail().unwrap().overshoot(), 0.0);
        assert_eq!(m.lens_follow().unwrap().overshoot(), 0.0);
        assert!(m.hop().is_zero());
    }

    #[test]
    fn fluid_overshoots_subtly_and_venom_stretches() {
        let m = Motion { style: Style::Fluid, ..Default::default() };
        let sp = Motion { style: Style::Springy, ..Default::default() };
        let panel_os = m.panel().unwrap().overshoot();
        let notify_os = m.notify().unwrap().overshoot();
        let resize_os = m.resize().unwrap().overshoot();
        assert!((0.01..=0.04).contains(&panel_os), "Fluid panel should be Calm + crisp subtle bounce, got {panel_os}");
        assert!((0.02..=0.06).contains(&notify_os) && notify_os > panel_os, "notifications bounce slightly livelier, got {notify_os}");
        assert!((0.02..=0.05).contains(&resize_os), "search/mixer resize has gentle bouncy cushion, got {resize_os}");
        assert!(sp.panel().unwrap().overshoot() > panel_os, "Springy remains noticeably bouncier than Fluid");
        assert!(m.retreat().unwrap().overshoot() < 0.01, "retreat lands decisively");
        assert!(m.menu_open().unwrap().overshoot() > 0.01 && m.menu_open().unwrap().overshoot() < 0.04, "menu_open has calm subtle bounce");
        assert!(m.menu_close().unwrap().overshoot() < 0.01, "menu reverse-morph lands cleanly");
        assert!(m.tab_slide().unwrap().overshoot() > 0.005 && m.tab_slide().unwrap().overshoot() < 0.03, "tab_slide glides with subtle cushion");
        assert_eq!(m.scroll().unwrap().overshoot(), 0.0, "inertial scroll never bounces past target");
        assert!(m.wheel_scroll().unwrap().omega >= 27.5 && m.wheel_scroll().unwrap().overshoot() < 0.002, "wheel_scroll is snappy-silky");
        assert!(m.lyrics_scroll().unwrap().omega <= 19.0 && m.lyrics_scroll().unwrap().overshoot() < 0.002, "lyrics_scroll glides smoothly without jitter");
        assert!(m.slider_glide().unwrap().omega >= 29.5 && m.slider_glide().unwrap().overshoot() < 0.005, "slider_glide is immediate and silky");
        assert!((Duration::from_millis(420)..=Duration::from_millis(500)).contains(&m.clip_drop()));
        let swipe_os = m.page_swipe().unwrap().overshoot();
        assert!((0.02..=0.05).contains(&swipe_os), "page_swipe lands with bouncy cushion, got {swipe_os}");
        let hglide_os = m.hover_glide().unwrap().overshoot();
        assert!((0.01..=0.03).contains(&hglide_os), "hover_glide glides crisply, got {hglide_os}");
        let txt_os = m.text_enter().unwrap().overshoot();
        assert!((0.025..=0.055).contains(&txt_os), "text_enter bounces crisply, got {txt_os}");
        assert!(m.collapse().unwrap().overshoot() < 0.01, "collapse tucks cleanly");
        assert!(m.window_morph().unwrap().overshoot() <= 0.005, "Apple window morph lands silky with zero dizzying overshoot");
        let card_os = m.card_enter().unwrap().overshoot();
        assert!((0.025..=0.055).contains(&card_os), "card_enter should bounce cleanly, got {card_os}");
        let grow_os = m.hover_grow().unwrap().overshoot();
        assert!((0.02..=0.05).contains(&grow_os), "hover_grow should cushion gently, got {grow_os}");
        let stack_os = m.stack_deploy().unwrap().overshoot();
        assert!((0.025..=0.055).contains(&stack_os), "stack_deploy cascades cleanly, got {stack_os}");
        let grp_target_os = m.group_target().unwrap().overshoot();
        assert!((0.03..=0.06).contains(&grp_target_os), "group_target should bloom crisply, got {grp_target_os}");
        let grp_pop_os = m.group_pop().unwrap().overshoot();
        assert!((0.025..=0.055).contains(&grp_pop_os), "group_pop should spring cleanly, got {grp_pop_os}");
        assert!(m.card_stagger(0).is_zero() && m.card_stagger(1) < m.card_stagger(4));
        assert!(m.card_stagger(99) <= Duration::from_millis(225));
        assert!((Duration::from_millis(420)..=Duration::from_millis(520)).contains(&m.ring_load()));
        assert_eq!(ring_fill(0.0, 0.72, Duration::ZERO, m.ring_load()), 0.0);
        let mid_ring = ring_fill(0.0, 0.72, Duration::from_millis(200), m.ring_load());
        assert!(mid_ring > 0.45 && mid_ring < 0.72, "ring_fill eases smoothly out: {mid_ring}");
        assert_eq!(ring_fill(0.0, 0.72, m.ring_load(), m.ring_load()), 0.72);
        assert_eq!(ring_fill(0.0, 0.72, Duration::ZERO, Duration::ZERO), 0.72);
        assert!(m.center_wave(0.0).is_zero() && m.center_wave(120.0) == m.center_wave(-120.0));
        assert!(m.center_wave(100.0) < m.center_wave(400.0) && m.center_wave(1e6) <= Duration::from_millis(50));
        assert!(m.center_emerge(0.0).unwrap().omega > m.center_emerge(1.0).unwrap().omega);
        assert!(m.venom_lead().unwrap().omega > m.venom_trail().unwrap().omega);
        assert!(m.morph_lag().unwrap().omega < m.panel().unwrap().omega);
        assert!(m.lens_follow().unwrap().omega > m.follow().unwrap().omega);
        let r = Motion { style: Style::Fluid, reduced: true, ..Default::default() };
        assert!(
            r.lens_follow().is_none()
                && r.venom_lead().is_none()
                && r.venom_trail().is_none()
                && r.morph_lag().is_none()
                && r.notify().is_none()
                && r.resize().is_none()
                && r.menu_open().is_none()
                && r.menu_close().is_none()
                && r.tab_slide().is_none()
                && r.scroll().is_none()
                && r.wheel_scroll().is_none()
                && r.lyrics_scroll().is_none()
                && r.slider_glide().is_none()
                && r.page_swipe().is_none()
                && r.hover_glide().is_none()
                && r.clip_drop().is_zero()
                && r.window_morph().is_none()
                && r.card_enter().is_none()
                && r.text_enter().is_none()
                && r.hover_grow().is_none()
                && r.stack_deploy().is_none()
                && r.group_target().is_none()
                && r.group_pop().is_none()
                && r.card_stagger(3).is_zero()
                && r.ring_load().is_zero()
                && r.center_emerge(0.0).is_none()
                && r.collapse().is_none()
                && r.menu_in().is_zero()
                && r.menu_out().is_zero()
                && r.center_wave(200.0).is_zero()
        );
    }

    #[test]
    fn scroll_spring_accumulates_and_preserves_position_across_refreshes() {
        let m = Motion::default();
        let t0 = Instant::now();
        let mut s = ScrollSpring::new(0.0, 800.0);
        assert_eq!(s.wheel(t0, 120.0, m.scroll()), 120.0);
        let mid = t0 + Duration::from_millis(40);
        assert_eq!(s.wheel(mid, 120.0, m.scroll()), 240.0);
        // Background refresh changes list height from 800 to 920: scroll target MUST stay 240!
        assert_eq!(s.preserve_bounds(mid + Duration::from_millis(20), 920.0, m.scroll()), 240.0);
        assert_eq!(s.target(), 240.0);
        // If list shrinks below target, it clamps smoothly.
        assert_eq!(s.preserve_bounds(mid + Duration::from_millis(40), 150.0, m.scroll()), 150.0);
        assert_eq!(s.value(mid + Duration::from_secs(2)), 150.0);
    }
}
