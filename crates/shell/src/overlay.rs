//! One screen: its two windows, the islands and whatever is open above them.
use crate::clips::Flight;
use crate::layout;
use crate::state::*;
use crate::surface::{px, Cx, Place, Surface};
use crate::ui::{Ctx, Spot};
use crate::views;
use crate::win;
use lumo_compose::parts::{Frame, Lens};
use lumo_compose::play::{self, Away, Carrier, Held};
use lumo_compose::{Backdrop, Bitmap, ClipDrop, ClipDropKind, DropShockwave, Gfx, GlassStyle, Layer, Shape, SoftPulse, Thumb, Thumbs, WindowMorph};
use lumo_core::config::{Edge, Island};
use lumo_core::{rect, Rect};
use lumo_motion::Motion;
use lumo_platform::taskbar::Strip;
use lumo_platform::util::Monitor;
use lumo_platform::wins::Landing;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;

/// Something open on a screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub what: What,
    pub monitor: isize,
    /// What it belongs to: an island, a button, the point of a click.
    pub from: Rect,
    /// User drag offset in DIPs while this panel/menu is open (`(0.0, 0.0)` when docked).
    pub offset: (f32, f32),
}

/// A window taken from the bar by its picture, on its way to another place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cargo {
    pub win: isize,
    /// The pointer, on the desktop, and where on the picture it holds it, in units of the interface.
    pub at: (i32, i32),
    pub grip: (f32, f32),
    /// The part of the desktop where letting go puts it back.
    pub home: Rect,
    /// Where it goes when it is let go now, if anywhere.
    pub to: Option<Landing>,
}

/// Which island a panel grows out of, if it does.
pub fn grows_from(st: &State, w: &What) -> Option<Island> {
    if st.cfg.bar.floating_panels || (matches!(w, What::Start) && st.cfg.bar.center_start) {
        None
    } else {
        panel_owner(st, w)
    }
}

/// The island that owns and morphs into a panel (when `floating_panels == false`).
/// Returns `None` if the user has hidden that island from `bar.order`, so the panel automatically
/// opens cleanly as a floating popover instead of vanishing.
pub fn panel_owner(st: &State, w: &What) -> Option<Island> {
    let has = |i: Island| {
        st.cfg.bar.order.contains(&i)
            || (i == Island::Activity && st.has_activity_pill())
            || (i == Island::Ai && st.has_ai_island())
    };
    // Preserve the owning island when navigating in-place into sub-panels (`Vault`, `Accounts`, `Shelf`, `Voice`)
    // so the card morphs seamlessly on the SAME island without jumping across the bar!
    if let Some(anchor) = st.panel_anchor {
        if matches!(w, What::Vault | What::Accounts | What::Shelf | What::Voice) && has(anchor) {
            return Some(anchor);
        }
    }
    let candidate = match w {
        // Start morphs cleanly up out of the main center pill (Video 1), falling back to Apps only if Pill is hidden.
        What::Start => Some(if has(Island::Pill) { Island::Pill } else { Island::Apps }),
        What::Home | What::Tools | What::Calc | What::Convert | What::Disk | What::Spaces | What::EditSpace | What::Habits | What::Notes | What::Code | What::Clips | What::Shelf | What::Vault | What::Shot | What::DropPreview | What::Update | What::Changelog => Some(Island::Pill),
        What::Voice => Some(if st.active_live().is_some() && st.has_activity_pill() { Island::Activity } else { Island::Pill }),
        What::Ai => Some(if has(Island::Ai) { Island::Ai } else { Island::Pill }),
        What::Call => Some(if st.has_activity_pill() { Island::Activity } else { Island::Pill }),
        What::Music => Some(if st.activity_pill() == Some(ActivityPill::Media) { Island::Activity } else { Island::Pill }),
        What::Notifications => Some(if has(Island::Clock) { Island::Clock } else { Island::Pill }),
        What::Mail => Some(if st.mail_owner == Island::Clock && has(Island::Clock) { Island::Clock } else { Island::Pill }),
        What::Quick(_) | What::Background => Some(Island::Status),
        What::Weather => Some(if has(Island::Pill) { Island::Pill } else { Island::Status }),
        What::Widget(Island::Apps) => None,
        What::Widget(i) => Some(if has(*i) { *i } else { Island::Pill }),
        _ => None,
    }?;
    has(candidate).then_some(candidate)
}
pub fn in_the_middle(st: &State, w: &What) -> bool {
    match w {
        What::Accounts => st.panel_anchor.is_none(),
        What::Settings(_) | What::Welcome(_) | What::Switcher | What::Uninstall | What::Tasks | What::ShotEditor => true,
        _ => false,
    }
}

/// How much of the bar a screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Here,
    /// Only the pill (plus Activity if `keep_live`), because the pill has news.
    Pill,
    /// ONLY the floating Live Activity island (`keep_live_visible == true`, NO main Pill!).
    Live,
    /// Nothing of it, but there is a panel in the middle of the screen.
    Panel,
    /// Nothing at all, and the window is gone too.
    Gone,
}

/// What decides about that.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scene {
    /// The bar is not wanted right now.
    pub away: bool,
    /// The pointer called it back.
    pub revealed: bool,
    /// Something belonging to the bar is open.
    pub used: bool,
    pub middle: bool,
    pub news: bool,
    /// Floating Live Activity stays visible solo while the rest of the bar is stowed.
    pub live: bool,
}
impl Side {
    pub fn of(s: Scene) -> Side {
        match s {
            _ if !s.away || s.revealed || s.used => Side::Here,
            _ if s.news => Side::Pill,
            _ if s.live => Side::Live,
            _ if s.middle => Side::Panel,
            _ => Side::Gone,
        }
    }
    pub fn shows(self, i: Island, keep_live: bool) -> bool {
        match self {
            Side::Here => true,
            Side::Pill => i == Island::Pill || (keep_live && i == Island::Activity),
            Side::Live => i == Island::Activity,
            Side::Panel | Side::Gone => false,
        }
    }
}

#[derive(Default, Clone)]
pub struct Shown {
    pub panel: Option<Panel>,
    pub menu: Option<Panel>,
    pub tip: Option<Panel>,
    /// The colour preview outlives hover and the bar itself.
    pub picker: Option<Panel>,
    /// An island under the pointer while it is being dragged, and the pointer's place.
    pub held: Option<(Island, f32)>,
    /// Live cursor position `(x, y)` in interface units while dragging the solo floating Live Activity pill.
    pub live_drag: Option<(f32, f32)>,
    pub cargo: Option<Cargo>,
    /// True while the user is actively dragging an open panel/menu (moves 1:1 with zero spring jitter).
    pub dragging_panel: bool,
    /// Monitor hosting the standalone screen-anchored notification toast card.
    pub toast_monitor: Option<isize>,
}

/// The layers of a screen, from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Menu,
    Toast,
    Sheet,
    Pop,
    Bar(Island),
}

pub struct Overlay {
    pub m: Monitor,
    pub scale: f32,
    pub ctx: Ctx,
    pub show: isize,
    pub input: isize,
    pub input_bounds: (i32, i32, i32, i32),
    gfx: Rc<Gfx>,
    _target: DesktopWindowTarget,
    /// The islands, and what opens above them.
    bars: ContainerVisual,
    panels: ContainerVisual,
    style: GlassStyle,
    shadow_dark: bool,
    wall: Option<Layer>,
    lens: Lens,
    thumbs: Thumbs,
    thumbs_at: Option<Instant>,
    thumbs_for: Vec<Thumb>,
    strip: Option<Strip>,
    strip_at: Option<Instant>,
    clamped_once: bool,
    pub bar: Vec<(Island, Surface)>,
    /// What takes each of them over the edge and back.
    carriers: Vec<(Island, Carrier)>,
    pop: Option<Surface>,
    sheet: Option<Surface>,
    toast: Option<Surface>,
    toast_pulse: Option<SoftPulse>,
    last_toast_seq: u64,
    drop_shockwave: Option<DropShockwave>,
    last_drop_seq: u64,
    menu: Option<Surface>,
    tip: Option<Surface>,
    /// The picture under the pointer, and the outline and the shade of the place the window goes to.
    cargo: Option<Surface>,
    target: Option<[Frame; 2]>,
    leaving: Vec<(Surface, Option<Carrier>)>,
    /// Drag previews fading out after a drop, and when to remove them.
    fading_drags: Vec<(ContainerVisual, Instant)>,
    /// Owned Apple-style window open/minimize/close morphs kept alive until completion, then released (`<= 2` concurrent).
    window_morphs: Vec<(WindowMorph, Instant)>,
    /// Owned GPU-composited curved clipboard copy-droplet flights (`<= 2` concurrent, released on completion).
    clip_drops: Vec<(ClipDrop, Instant)>,
    /// Only one screenshot can own the pill. Fading clipboard drags are independent.
    shot_flight: Option<ContainerVisual>,
    /// What is being dragged out of the stash.
    held: Option<Held>,
    region: Vec<(i32, i32, i32, i32, i32)>,
    pub side: Side,
    /// The pill is out without the others, so it takes the middle of the screen.
    alone: bool,
    /// What was out of sight goes to its new place unseen.
    unseen: bool,
    /// Something is full screen here, and the edge belongs to it.
    kept_off: bool,
    hide_at: Option<Instant>,
    /// Dirty topic bits accumulated while this screen was hidden (`Side::Gone`) so WARP/D2D
    /// never rasterizes invisible surfaces on background ticks.
    deferred_dirty: u32,
    /// Dirty topic bits accumulated for stowed bar islands while `Side::Panel` or `Side::Pill`
    /// hides the bar (e.g. during a standalone Toast) so WARP never rasterizes off-screen islands.
    deferred_bar_dirty: u32,
    /// Last OTP digits shown on `Island::Pill` so fresh 2FA arrivals fire `Glass::otp_pop` once.
    last_otp_digits: Option<String>,
}

impl Overlay {
    pub fn new(gfx: &Rc<Gfx>, st: &State, m: &Monitor) -> Result<Overlay> {
        let (show, input) = win::pair(m.x, m.y, m.w, m.h)?;
        Self::inside(gfx, st, m, show, input).inspect_err(|_| {
            win::destroy(input);
            win::destroy(show);
        })
    }
    fn inside(gfx: &Rc<Gfx>, st: &State, m: &Monitor, show: isize, input: isize) -> Result<Overlay> {
        let scale = m.scale * st.cfg.general.size.factor_for(m.h as f32 / m.scale);
        let c = &gfx.compositor;
        // Not the topmost layer: live pictures of windows go above it.
        let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(lumo_platform::util::hwnd(show), false)? };
        let root = c.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let (bars, panels) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        root.Children()?.InsertAtTop(&bars)?;
        root.Children()?.InsertAtTop(&panels)?;
        let toast_pulse = SoftPulse::new(gfx).ok();
        if let Some(ref pulse) = toast_pulse {
            let _ = panels.Children().and_then(|ch| ch.InsertAtBottom(&pulse.visual));
        }
        let drop_shockwave = DropShockwave::new(gfx).ok();
        if let Some(ref sw) = drop_shockwave {
            let _ = panels.Children().and_then(|ch| ch.InsertAtTop(&sw.visual));
        }
        let o = Overlay {
            ctx: Ctx { apps: 0, monitor: m.id, w: m.w as f32 / scale, h: m.h as f32 / scale },
            m: m.clone(),
            scale,
            show,
            input,
            input_bounds: (0, 0, 1, 1),
            gfx: gfx.clone(),
            _target: target,
            bars,
            panels,
            style: GlassStyle::new(gfx, Backdrop::Solid, scale, Self::shadow(st))?,
            shadow_dark: st.pal.dark,
            wall: None,
            lens: Lens::new(gfx)?,
            thumbs: Thumbs::new(show),
            thumbs_at: None,
            thumbs_for: vec![],
            strip: None,
            strip_at: None,
            clamped_once: false,
            bar: vec![],
            carriers: vec![],
            pop: None,
            sheet: None,
            toast: None,
            toast_pulse,
            last_toast_seq: 0,
            drop_shockwave,
            last_drop_seq: 0,
            menu: None,
            tip: None,
            cargo: None,
            target: None,
            leaving: vec![],
            fading_drags: vec![],
            window_morphs: vec![],
            clip_drops: vec![],
            shot_flight: None,
            held: None,
            region: vec![],
            side: Side::Here,
            alone: false,
            unseen: false,
            kept_off: false,
            hide_at: None,
            deferred_dirty: 0,
            deferred_bar_dirty: 0,
            last_otp_digits: None,
        };
        o.configure_lens(st, Motion { reduced: !st.cfg.look.animations, ..Default::default() });
        win::visible(show, true);
        win::visible(input, true);
        Ok(o)
    }
    fn shadow(st: &State) -> f32 {
        if st.pal.dark {
            1.0
        } else {
            0.55
        }
    }
    /// Pixels of the window as units of the interface.
    pub fn point(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale, y as f32 / self.scale)
    }
    /// Pixels of the desktop as units of the interface on this screen.
    pub fn desktop_point(&self, sx: i32, sy: i32) -> (f32, f32) {
        self.point(sx - self.m.x, sy - self.m.y)
    }

    /// Push wave/magnification configuration into the compositor lens property set.
    pub fn configure_lens(&self, st: &State, motion: Motion) {
        let on = !motion.reduced;
        let _ = self.lens.configure(
            self.scale,
            on && st.cfg.bar.magnify,
            st.cfg.bar.magnify_scale,
            on && st.cfg.bar.wave,
            on && st.cfg.bar.venom,
            st.cfg.bar.edge == Edge::Bottom,
        );
    }

    /// Glass made of a blurred picture of the wallpaper; `None` for live blur or a plain colour.
    /// `in_place`: keeps active pages & springs alive (zero stutter when switching packs/accents).
    pub fn restyle(&mut self, st: &State, motion: Motion, solid: bool, wall: Option<&Rc<Bitmap>>, in_place: bool) -> Result<()> {
        self.configure_lens(st, motion);
        let backdrop = match wall {
            _ if solid => {
                self.wall = None;
                Backdrop::Solid
            }
            Some(b) => {
                let l = self.gfx.layer()?;
                l.paint(b.w as f32, b.h as f32, 1.0, |p| p.image(b, p.area(), 0.0, 1.0))?;
                l.stretch()?;
                let brush = l.brush().cast()?;
                self.wall = Some(l);
                Backdrop::Wallpaper(brush)
            }
            None => {
                self.wall = None;
                Backdrop::Live
            }
        };
        if self.shadow_dark == st.pal.dark {
            self.style = GlassStyle::with_shadow(backdrop, self.style.shadow.clone(), self.style.shadow_reach);
        } else {
            self.style = GlassStyle::new(&self.gfx, backdrop, self.scale, Self::shadow(st))?;
            self.shadow_dark = st.pal.dark;
        }
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        for s in self.bar.iter_mut().map(|b| &mut b.1).chain([&mut self.pop, &mut self.sheet, &mut self.toast, &mut self.menu, &mut self.tip, &mut self.cargo].into_iter().flatten()) {
            if in_place {
                s.restyle_in_place(&cx, &self.style)?;
            } else {
                s.redo(&cx, &self.style)?;
            }
        }
        self.target = None;
        Ok(())
    }

    /// Drop any cached wallpaper backdrop layer to reclaim GPU/private memory.
    pub fn drop_wall(&mut self) {
        self.wall = None;
    }
    /// Release the DWM thumbnail device when no window preview, switcher, or live video/stream is shown.
    pub fn release_thumbs_if_idle(&mut self) {
        let has_video_bar = self.bar.iter().any(|(_, s)| !s.page.out.thumbs.is_empty());
        if self.cargo.is_none()
            && self.thumbs_for.is_empty()
            && !has_video_bar
            && !matches!(self.sheet.as_ref().map(|s| &s.what), Some(What::Switcher))
            && !matches!(self.pop.as_ref().map(|s| &s.what), Some(What::Windows(_) | What::Music | What::Call))
        {
            self.thumbs.release_device();
        }
    }

    /// Keep maximised windows off the bar.
    pub fn reserve(&mut self, st: &State, on: bool) {
        if !on {
            self.strip = None;
            self.strip_at = None;
            self.clamped_once = false;
            return;
        }
        let height = (layout::strip(st) * self.scale).round() as i32;
        let top = st.cfg.bar.edge == Edge::Top;
        self.strip.get_or_insert_with(|| Strip::new(self.show, win::STRIP)).set(&self.m, top, height);
        self.strip_at = Some(Instant::now());
        if !self.clamped_once {
            self.clamped_once = true;
            let work = if top {
                rect(self.m.x as f32, (self.m.y + height) as f32, self.m.w as f32, (self.m.h - height).max(100) as f32)
            } else {
                rect(self.m.x as f32, self.m.y as f32, self.m.w as f32, (self.m.h - height).max(100) as f32)
            };
            let _ = lumo_platform::wins::clamp_maximized_windows(self.m.id, work);
        }
    }
    /// Re-apply the reserved strip if Explorer dropped it from this screen's work area.
    pub fn check_strip(&mut self, st: &State) {
        if self.strip.is_none() || self.strip_at.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let height = (layout::strip(st) * self.scale).round() as i32;
        let top = st.cfg.bar.edge == Edge::Top;
        if lumo_platform::taskbar::work_area(self.m.id).is_some_and(|w| lumo_platform::taskbar::strip_uncovered(w, &self.m, top, height)) {
            self.reserve(st, true);
        }
    }
    /// The part of the monitor the bar needs, down to the edge: `left, top, right, bottom`.
    pub fn area(&self, st: &State) -> (i32, i32, i32, i32) {
        let (m, h) = (&self.m, ((layout::strip(st) + 4.0 - layout::MARGIN) * self.scale).round() as i32);
        match st.cfg.bar.edge {
            Edge::Bottom => (m.x, m.y + m.h - h, m.x + m.w, m.y + m.h),
            Edge::Top => (m.x, m.y, m.x + m.w, m.y + h),
        }
    }
    pub fn forget_strip(&mut self) {
        self.strip = None;
        self.strip_at = None;
        self.clamped_once = false;
    }

    /// Bring everything on this screen in line with the state.
    /// Returns `Ok(true)` if any visible surface was updated/painted, or `Ok(false)` when skipped while hidden.
    pub fn refresh(&mut self, st: &State, motion: Motion, shown: &Shown, dirty: u32) -> Result<bool> {
        let sh = self.gfx.shared.clone();
        let mine = |p: &Option<Panel>| p.clone().filter(|p| p.monitor == self.m.id);
        let (mut panel, menu, tip) = (mine(&shown.panel), mine(&shown.menu), mine(&shown.picker).or_else(|| mine(&shown.tip)));
        let want_toast = st.standalone_toast().is_some() && shown.toast_monitor.unwrap_or(st.main) == self.m.id;
        let bar_has_morphed = self.bar.iter().any(|(_, s)| !matches!(s.what, What::Island(_)));
        // Skip Direct2D/WARP rasterization while this screen is completely hidden (`Side::Gone`)
        // and no floating/morphed panel, menu, tip, toast, or drag needs to close or update!
        if self.side == Side::Gone
            && !self.bar.is_empty()
            && !bar_has_morphed
            && panel.is_none()
            && menu.is_none()
            && tip.is_none()
            && !want_toast
            && shown.cargo.is_none()
            && self.pop.is_none()
            && self.sheet.is_none()
            && self.toast.is_none()
            && self.menu.is_none()
            && self.tip.is_none()
            && self.cargo.is_none()
            && shown.held.is_none()
        {
            self.deferred_dirty |= dirty;
            return Ok(false);
        }
        let dirty = dirty | std::mem::take(&mut self.deferred_dirty);
        let grown = panel.as_ref().and_then(|p| Some((grows_from(st, &p.what)?, views::size(st, &sh, self.ctx, &p.what))));
        let first = self.bar.is_empty();
        let keep_live = st.cfg.alerts.keep_live_visible;
        let skip_bar = !first && self.side == Side::Panel && grown.is_none() && shown.held.is_none() && !bar_has_morphed;
        let mut places: Vec<(Island, Rect)> = if skip_bar {
            self.deferred_bar_dirty |= dirty;
            self.bar.iter().map(|(i, s)| (*i, s.rect)).collect()
        } else {
            layout::islands(st, &sh, &mut self.ctx, grown)
        };
        // Never open or keep an empty `...` overflow apps square (e.g. when closing a Live Activity
        // panel gave `Island::Apps` back all its width on this frame).
        if matches!(panel.as_ref().map(|p| &p.what), Some(What::Widget(Island::Apps)))
            && views::bar::partition_app_entries(st, self.ctx.monitor, self.ctx.apps).1.is_empty()
        {
            panel = None;
        }
        let bar_dirty = if skip_bar {
            0
        } else if self.side == Side::Here {
            dirty | std::mem::take(&mut self.deferred_bar_dirty)
        } else {
            dirty | self.deferred_bar_dirty
        };
        let bottom = st.cfg.bar.edge == Edge::Bottom;
        let edge = if bottom { (0.5, 1.0) } else { (0.5, 0.0) };
        let size = (self.m.w as f32, self.m.h as f32);
        if !skip_bar {
            // Adding a pin changes the width of the whole bar. Keep the switches under the pointer.
            if matches!(panel.as_ref().map(|p| &p.what), Some(What::Quick(Quick::Tray))) {
                let old = self.surface(Slot::Bar(Island::Status)).filter(|s| s.what == What::Quick(Quick::Tray));
                if let (Some(old), Some((_, new))) = (old, places.iter().find(|p| p.0 == Island::Status)) {
                    let dx = old.rect.x - new.x;
                    places.retain_mut(|(i, r)| {
                        r.x += dx;
                        *i == Island::Status || (r.x >= layout::MARGIN && r.right() <= self.ctx.w - layout::MARGIN)
                    });
                }
            }
            if self.alone {
                if let Some(p) = places.iter_mut().find(|p| p.0 == Island::Pill) {
                    p.1.x = ((self.ctx.w - p.1.w) / 2.0).round();
                }
            }
            // Solo floating Live Activity (`Side::Live`, bar auto-hidden with `keep_live_visible`):
            // position on the magnetic top/bottom grid (centered by default!), or 1:1 under cursor while dragging.
            if self.side == Side::Live && grown.is_none_or(|(owner, _)| owner != Island::Activity) {
                if let Some(p) = places.iter_mut().find(|p| p.0 == Island::Activity) {
                    if let Some((dx, dy)) = shown.live_drag {
                        let x = (dx - p.1.w * 0.5).clamp(layout::MARGIN, (self.ctx.w - p.1.w - layout::MARGIN).max(layout::MARGIN));
                        let y = (dy - p.1.h * 0.5).clamp(layout::MARGIN, (self.ctx.h - p.1.h - layout::MARGIN).max(layout::MARGIN));
                        p.1 = rect(x.round(), y.round(), p.1.w, p.1.h);
                    } else {
                        p.1 = layout::live_float_rect(self.ctx, st.cfg.bar.live_pos, p.1.w, p.1.h);
                    }
                }
            }
            if let Some((i, x)) = shown.held {
                if let Some(p) = places.iter_mut().find(|p| p.0 == i) {
                    p.1.x = x - p.1.w / 2.0;
                }
            }
            // Apply user drag offset to any morphed bar panel smoothly clamped inside the monitor.
            if let (Some((owner, _)), Some(p)) = (grown, &panel) {
                if p.offset != (0.0, 0.0) {
                    if let Some(slot) = places.iter_mut().find(|x| x.0 == owner) {
                        slot.1 = layout::clamp_rect(self.ctx, slot.1, p.offset);
                    }
                }
            }
            let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
            let unseen = std::mem::take(&mut self.unseen);
            let pill_target = places.iter().find(|p| p.0 == Island::Pill).map(|p| p.1);

            let mut old = std::mem::take(&mut self.bar);
            for (i, r) in &places {
                let what = panel.as_ref().map(|p| &p.what).filter(|_| grown.is_some_and(|(owner, _)| owner == *i)).cloned().unwrap_or(What::Island(*i));
                let is_dragged_panel = shown.dragging_panel && grown.is_some_and(|(owner, _)| owner == *i);
                let island_visible = self.side.shows(*i, keep_live) || grown.is_some_and(|(owner, _)| owner == *i);
                match old.iter().position(|b| b.0 == *i) {
                    Some(k) => {
                        let (_, mut s) = old.remove(k);
                        // Do NOT rasterize stowed off-screen islands while `Side::Pill` / `Side::Gone`
                        // unless a morphed bar panel is closing and needs `Island::Apps` mark to reset.
                        if !first && !island_visible && !bar_has_morphed && matches!(s.what, What::Island(_)) && matches!(what, What::Island(_)) {
                            self.deferred_bar_dirty |= dirty;
                            self.bar.push((*i, s));
                            continue;
                        }
                        let held = shown.held.is_some_and(|h| h.0 == *i)
                            || (*i == Island::Activity && shown.live_drag.is_some())
                            || is_dragged_panel;
                        let opens = matches!(s.what, What::Island(_)) && !matches!(what, What::Island(_));
                        let closes = !matches!(s.what, What::Island(_)) && matches!(what, What::Island(_));
                        let pill_morph = matches!(*i, Island::Pill | Island::Activity)
                            && ((r.h - s.rect.h).abs() > 8.0 || (r.w - s.rect.w).abs() > 36.0 || (r.y - s.rect.y).abs() > 2.0);
                        let pill_alert = matches!(*i, Island::Pill | Island::Activity)
                            && matches!(what, What::Island(Island::Pill | Island::Activity) | What::Call)
                            && (matches!(st.pill(), Pill::Toast | Pill::Code) || st.active_live().is_some());
                        let panel_resize = !matches!(what, What::Island(_)) && !opens && ((r.h - s.rect.h).abs() > 4.0 || (r.w - s.rect.w).abs() > 4.0);
                        let start_or_mixer_resize = panel_resize && matches!(what, What::Start | What::Quick(Quick::Main));
                        let growing = opens || r.h > s.rect.h + 4.0 || r.w > s.rect.w + 4.0;
                        let edge_throw = matches!(what, What::Island(_)) && (r.y - s.rect.y).abs() > 40.0;
                        let otp_elevating = *i == Island::Pill && matches!(what, What::Island(Island::Pill)) && (r.y - s.rect.y).abs() > 2.0;
                        // Growing, alerts, split-edge throws, Start search, and Volume mixer resizes bounce smoothly; closing tucks back cleanly.
                        let spring = match panel {
                            _ if held || unseen => None,
                            _ if edge_throw => motion.panel(),
                            None if closes => motion.retreat(),
                            None if otp_elevating => motion.notify(),
                            None if pill_alert && growing => motion.notify(),
                            None if r.w <= s.rect.w && r.h <= s.rect.h => motion.retreat(),
                            _ if start_or_mixer_resize => motion.resize(),
                            _ if matches!(what, What::Call) => motion.notify(),
                            _ if panel_resize && !growing => motion.retreat(),
                            _ => motion.panel(),
                        };
                        let secondary = if st.cfg.bar.venom && !held && !unseen && !closes && (opens || pill_morph || panel_resize || edge_throw) {
                            motion.morph_lag()
                        } else {
                            None
                        };
                        s.update_fluid(&cx, &what, *r, bar_dirty, spring, secondary, growing)?;
                        if *i == Island::Pill {
                            let cur_otp = (matches!(what, What::Island(Island::Pill)) && st.pill() == Pill::Code)
                                .then(|| st.code.as_ref().map(|c| c.digits.clone()))
                                .flatten();
                            if cur_otp.is_some() && cur_otp != self.last_otp_digits {
                                let _ = s.glass.otp_pop(motion.notify());
                            }
                            self.last_otp_digits = cur_otp;
                        }
                        if opens || held {
                            s.glass.lift(0.0, motion.feedback())?;
                            // Panels lie above the other islands.
                            if let Some((_, c)) = self.carriers.iter().find(|c| c.0 == *i) {
                                self.bars.Children()?.Remove(&c.visual)?;
                                self.bars.Children()?.InsertAtTop(&c.visual)?;
                            }
                        }
                        if *i == Island::Apps {
                            s.page.turn(&cx, panel.as_ref().is_some_and(|p| p.what == What::Start))?;
                        }
                        if *i == Island::Ai {
                            let pulse = st.ai_status.any_working
                                && !motion.reduced
                                && self.side.shows(Island::Ai, keep_live)
                                && matches!(what, What::Island(Island::Ai));
                            let _ = s.set_working_pulse(pulse);
                        }
                        self.bar.push((*i, s));
                    }
                    None => {
                        let island_edge = if st.cfg.bar.edge_for(*i) == Edge::Bottom { (0.5, 1.0) } else { (0.5, 0.0) };
                        let anchor = if *i == Island::Activity { (0.0, island_edge.1) } else { island_edge };
                        let mut s = Surface::new(&cx, &self.style, size, &what, *r, anchor)?;
                        if *i == Island::Ai {
                            let pulse = st.ai_status.any_working
                                && !motion.reduced
                                && self.side.shows(Island::Ai, keep_live)
                                && matches!(what, What::Island(Island::Ai));
                            let _ = s.set_working_pulse(pulse);
                        }
                        let c = Carrier::new(&self.gfx, &s.glass)?;
                        self.bars.Children()?.InsertAtTop(&c.visual)?;
                        if first || !self.side.shows(*i, keep_live) {
                            c.stow()?;
                            s.glass.show()?;
                        } else if *i == Island::Activity {
                            // Transient/live mini-pill emerges smoothly out of the right edge of the adjacent Pill!
                            let adj = pill_target.unwrap_or(*r);
                            let sliver = Shape {
                                rect: px(rect(adj.right() - 4.0, adj.y, 8.0, adj.h), self.scale),
                                radius: (adj.h * 0.5) * self.scale,
                            };
                            let dest = Shape {
                                rect: px(*r, self.scale),
                                radius: views::radius(st, &what, r.h) * self.scale,
                            };
                            s.glass.emerge_from_pill(sliver, dest, motion.notify(), motion.content_in())?;
                        } else {
                            s.glass.pop_in(px(*r, self.scale).center_point(), motion.popover())?;
                        }
                        self.carriers.push((*i, c));
                        self.bar.push((*i, s));
                    }
                }
            }
            for (i, s) in old {
                if i == Island::Activity {
                    // Disappearing mini-pill smoothly absorbs back into the adjacent Pill edge!
                    let adj = pill_target.unwrap_or(s.rect);
                    let sliver = Shape {
                        rect: px(rect(adj.right() - 4.0, adj.y, 6.0, adj.h), self.scale),
                        radius: (adj.h * 0.5) * self.scale,
                    };
                    s.glass.absorb_into_pill(sliver, motion.collapse(), motion.popover())?;
                } else {
                    s.glass.pop_out(motion.popover())?;
                }
                let c = self.carriers.iter().position(|c| c.0 == i).map(|k| self.carriers.remove(k).1);
                self.leaving.push((s, c));
            }
        }

        if first {
            self.carry(st, motion, None, |i| self.side.shows(i, keep_live).then_some(true));
        }
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };

        // What floats: at most one popover, one sheet, one menu, one tooltip.
        let floating = |p: &Option<Panel>, sheet: bool| p.clone().filter(|p| grown.is_none() && in_the_middle(st, &p.what) == sheet);
        let apps = places.iter().find(|i| i.0 == Island::Apps && st.cfg.bar.magnify).map(|i| i.1);
        let rect_of = |p: &Panel| {
            let s = views::size(st, &sh, cx.ctx, &p.what);
            let base = match &p.what {
                w if in_the_middle(st, w) => layout::middle(cx.ctx, s),
                What::Start if st.cfg.bar.center_start => layout::center_start(st, cx.ctx, s),
                What::Menu(_) => layout::at(st, cx.ctx, p.from.x, p.from.y, s),
                // Magnified apps reach above the bar.
                What::Tip(_) => layout::above(st, cx.ctx, p.from, s, if apps.is_some_and(|a| a.contains(p.from.cx(), p.from.cy())) { 14.0 } else { 8.0 }),
                What::BarGroup(_) => layout::above(st, cx.ctx, p.from, s, 10.0),
                w if st.cfg.bar.floating_panels && panel_owner(st, w).is_some() => layout::popover(st, cx.ctx, p.from, s),
                _ => layout::above(st, cx.ctx, p.from, s, 10.0),
            };
            if p.offset != (0.0, 0.0) {
                layout::clamp_rect(cx.ctx, base, p.offset)
            } else {
                base
            }
        };
        let slots = [
            (&mut self.pop, floating(&panel, false), edge, false),
            (&mut self.sheet, floating(&panel, true), (0.5, 0.5), false),
            (&mut self.menu, menu, edge, true),
            (&mut self.tip, tip, edge, false),
        ];
        for (slot, want, anchor, is_menu) in slots {
            match (slot.as_mut(), want) {
                (Some(s), Some(p)) => {
                    let r = rect_of(&p);
                    let jump = matches!(p.what, What::Menu(_)) && s.what != p.what;
                    // From one app to the next the pointer is waiting for the pictures.
                    let quick = s.what == p.what || matches!((&s.what, &p.what), (What::Windows(_), What::Windows(_)));
                    let resizing = !jump && matches!(p.what, What::Start | What::Quick(Quick::Main)) && ((r.h - s.rect.h).abs() > 4.0 || (r.w - s.rect.w).abs() > 4.0);
                    let sp = if shown.dragging_panel || jump {
                        None
                    } else if resizing {
                        motion.resize()
                    } else {
                        motion.follow().filter(|_| quick).or(motion.panel())
                    };
                    let sec = (resizing && st.cfg.bar.venom).then(|| motion.morph_lag()).flatten();
                    s.update_fluid(&cx, &p.what, r, dirty, sp, sec, r.h >= s.rect.h)?;
                    if p.what == What::Switcher && st.switch_dir != 0 {
                        let _ = s.nudge_x(st.switch_dir as f32 * 22.0 * self.scale, motion.follow());
                    }
                }
                (None, Some(p)) => {
                    let r = rect_of(&p);
                    let centered_start = matches!(p.what, What::Start) && st.cfg.bar.center_start;
                    let menu_from_bar = is_menu && (if bottom { p.from.y > self.ctx.h - layout::strip(st) - 8.0 } else { p.from.y < layout::strip(st) + 8.0 });
                    let use_anchor = if centered_start {
                        (0.5, if bottom { 1.0 } else { 0.0 })
                    } else if is_menu && !menu_from_bar {
                        (0.0, 0.0)
                    } else {
                        anchor
                    };
                    let s = Surface::new(&cx, &self.style, size, &p.what, r, use_anchor)?;
                    self.panels.Children()?.InsertAtTop(&s.glass.root)?;
                    if is_menu {
                        // Every left-click / context menu bounces open smoothly via `Glass::menu_open`,
                        // mirroring `Glass::menu_close` on exit.
                        let to_shape = Shape { rect: px(r, self.scale), radius: views::radius(st, &p.what, r.h) * self.scale };
                        let from_shape = if menu_from_bar {
                            let bh = views::bar::height(st);
                            let by = if bottom { self.ctx.h - layout::MARGIN - bh } else { layout::MARGIN };
                            let start_w = r.w.min(130.0);
                            let start_r = rect(
                                (r.cx() - start_w * 0.5).clamp(layout::MARGIN, (self.ctx.w - start_w - layout::MARGIN).max(layout::MARGIN)),
                                by,
                                start_w,
                                bh,
                            );
                            Some(Shape { rect: px(start_r, self.scale), radius: (bh * 0.5) * self.scale })
                        } else {
                            None
                        };
                        let dy = if bottom { 12.0 } else { -12.0 } * self.scale;
                        let sec = st.cfg.bar.venom.then(|| motion.morph_lag()).flatten();
                        s.glass.menu_open(
                            from_shape,
                            to_shape,
                            (p.from.x * self.scale, p.from.y * self.scale),
                            dy,
                            motion.menu_open(),
                            sec,
                            motion.menu_in(),
                        )?;
                    } else if let What::BarGroup(gid) = &p.what {
                        let apps_origin = places
                            .iter()
                            .find(|(i, _)| *i == Island::Apps)
                            .map(|(_, ar)| (ar.x, ar.y));
                        let from_icon = st
                            .group_icon_rects
                            .borrow()
                            .get(gid)
                            .copied()
                            .and_then(|local| apps_origin.map(|(ox, oy)| rect(ox + local.x, oy + local.y, local.w, local.h)))
                            .unwrap_or(p.from);
                        lumo_compose::play::group_morph_in(&s.glass, px(from_icon, self.scale), px(r, self.scale), self.scale, motion.reduced)?;
                    } else {
                        let at = match &p.what {
                            _ if use_anchor == (0.5, 0.5) => (r.cx(), r.cy()),
                            _ => (p.from.cx(), if bottom { r.bottom() } else { r.y }),
                        };
                        let time = if p.what == What::Switcher { motion.popover().mul_f32(0.75) } else { motion.popover() };
                        let dy = if use_anchor == (0.5, 0.5) { 0.0 } else if bottom { 16.0 } else { -16.0 } * self.scale;
                        s.glass.pop_in_fluid((at.0 * self.scale, at.1 * self.scale), dy, motion.panel(), time)?;
                    }
                    *slot = Some(s);
                }
                (Some(_), None) => {
                    let s = slot.take().unwrap();
                    let dy = if anchor == (0.5, 0.5) { 0.0 } else if bottom { 16.0 } else { -16.0 } * self.scale;
                    let out_dur = if is_menu {
                        let (ax, ay) = s.glass.anchor();
                        let pr = px(s.rect, self.scale);
                        let fallback = (pr.x + pr.w * ax, pr.y + pr.h * ay);
                        let dur = motion.menu_out();
                        s.glass.menu_close(fallback, dy, motion.menu_close(), None, dur)?;
                        dur
                    } else if let What::BarGroup(gid) = &s.what {
                        let apps_origin = places
                            .iter()
                            .find(|(i, _)| *i == Island::Apps)
                            .map(|(_, ar)| (ar.x, ar.y));
                        let bh = views::bar::height(st);
                        let by = if bottom { self.ctx.h - layout::MARGIN - bh } else { layout::MARGIN };
                        let fallback_icon = rect(s.rect.cx() - 18.0, by + (bh - 36.0) * 0.5, 36.0, 36.0);
                        let to_icon = st
                            .group_icon_rects
                            .borrow()
                            .get(gid)
                            .copied()
                            .and_then(|local| apps_origin.map(|(ox, oy)| rect(ox + local.x, oy + local.y, local.w, local.h)))
                            .unwrap_or(fallback_icon);
                        lumo_compose::play::group_morph_out(&s.glass, px(s.rect, self.scale), px(to_icon, self.scale), self.scale, motion.reduced)?;
                        Duration::from_millis(if motion.reduced { 90 } else { 250 })
                    } else {
                        let dur = if motion.reduced {
                            Duration::ZERO
                        } else {
                            motion.popover().max(Duration::from_millis(185))
                        };
                        s.glass.pop_out_fluid(dy, motion.retreat(), dur)?;
                        dur
                    };
                    if self.side == Side::Gone && !out_dur.is_zero() {
                        let end = Instant::now() + out_dur + Duration::from_millis(60);
                        self.hide_at = Some(self.hide_at.map_or(end, |cur| cur.max(end)));
                    }
                    self.leaving.push((s, None));
                }
                (None, None) => {}
            }
        }

        // Standalone screen-anchored Notification & Screenshot toast surface: bouncy side-corner
        // pop-in, elastic same-card content swap, opposite-side avoidance, and smooth bouncy slide-out!
        let open_panel_rect = grown
            .and_then(|(owner, _)| self.bar.iter().find(|b| b.0 == owner).map(|b| b.1.rect))
            .or_else(|| self.pop.as_ref().map(|s| s.rect))
            .or_else(|| self.sheet.as_ref().map(|s| s.rect));
        let bar_bounds = places
            .iter()
            .filter(|(i, _)| grown.is_none_or(|(owner, _)| owner != *i))
            .map(|(_, r)| *r)
            .reduce(|a, b| {
                let x = a.x.min(b.x);
                let y = a.y.min(b.y);
                let right = a.right().max(b.right());
                let bottom = a.bottom().max(b.bottom());
                rect(x, y, right - x, bottom - y)
            });
        // Derive exact corner/edge anchor `(ax, ay)` and corner-directed `(dx, dy)` offset from
        // the ACTUAL placed toast rect `r` so opposite-side avoidance always pops out of and
        // collapses back into whichever corner/edge the card landed on.
        let toast_anchor_of = |r: Rect| -> (f32, f32) {
            let ax = if r.cx() < self.ctx.w * 0.34 {
                0.0
            } else if r.cx() > self.ctx.w * 0.66 {
                1.0
            } else {
                0.5
            };
            let ay = if r.cy() < self.ctx.h * 0.5 { 0.0 } else { 1.0 };
            (ax, ay)
        };
        let corner_delta = |r: Rect| -> (f32, f32) {
            let (ax, ay) = toast_anchor_of(r);
            match (ax, ay) {
                (1.0, 1.0) => (30.0 * self.scale, 24.0 * self.scale),
                (0.0, 1.0) => (-30.0 * self.scale, 24.0 * self.scale),
                (1.0, 0.0) => (30.0 * self.scale, -24.0 * self.scale),
                (0.0, 0.0) => (-30.0 * self.scale, -24.0 * self.scale),
                (_, 0.0) => (0.0, -34.0 * self.scale),
                _ => (0.0, 34.0 * self.scale),
            }
        };
        match (self.toast.as_mut(), want_toast) {
            (Some(s), true) => {
                let sz = views::size(st, &sh, cx.ctx, &What::Toast);
                let r = layout::toast(st, cx.ctx, sz, self.side == Side::Here, bar_bounds, open_panel_rect);
                let anchor = toast_anchor_of(r);
                let _ = s.glass.set_anchor(anchor.0, anchor.1);
                s.update_fluid(&cx, &What::Toast, r, dirty, motion.notify(), motion.morph_lag(), r.h >= s.rect.h)?;
                if let Some(t) = st.active_toast() {
                    if st.cfg.alerts.pulse && t.seq != self.last_toast_seq {
                        self.last_toast_seq = t.seq;
                        let accent = st.sender_color(&t.note).unwrap_or(st.pal.accent);
                        if let Some(ref pulse) = self.toast_pulse {
                            let _ = pulse.trigger(&self.gfx, px(r, self.scale), views::radius(st, &What::Toast, r.h) * self.scale, self.scale, accent, motion.reduced);
                        }
                    } else if !st.cfg.alerts.pulse {
                        if let Some(ref pulse) = self.toast_pulse {
                            let _ = pulse.stop();
                        }
                    }
                }
            }
            (None, true) => {
                let sz = views::size(st, &sh, cx.ctx, &What::Toast);
                let r = layout::toast(st, cx.ctx, sz, self.side == Side::Here, bar_bounds, open_panel_rect);
                let anchor = toast_anchor_of(r);
                // If a previous toast is mid-collapse, revive & reuse it cleanly instead of
                // spawning a second overlapping card at the same corner!
                if let Some(pos) = self.leaving.iter().position(|(s, c)| c.is_none() && s.what == What::Toast) {
                    let (mut s, _) = self.leaving.remove(pos);
                    let _ = s.glass.set_anchor(anchor.0, anchor.1);
                    s.glass.revive(motion.notify(), motion.content_in())?;
                    s.update_fluid(&cx, &What::Toast, r, dirty | views::topic::NOTES | views::topic::VIEW, motion.notify(), motion.morph_lag(), r.h >= s.rect.h)?;
                    self.toast = Some(s);
                } else {
                    let s = Surface::new(&cx, &self.style, size, &What::Toast, r, anchor)?;
                    self.panels.Children()?.InsertAtTop(&s.glass.root)?;
                    let (dx, dy) = corner_delta(r);
                    s.glass.corner_pop_in(dx, dy, motion.notify(), motion.popover())?;
                    self.toast = Some(s);
                }
                if let Some(t) = st.active_toast() {
                    self.last_toast_seq = t.seq;
                    if st.cfg.alerts.pulse {
                        let accent = st.sender_color(&t.note).unwrap_or(st.pal.accent);
                        if let Some(ref pulse) = self.toast_pulse {
                            let _ = pulse.trigger(&self.gfx, px(r, self.scale), views::radius(st, &What::Toast, r.h) * self.scale, self.scale, accent, motion.reduced);
                        }
                    }
                }
            }
            (Some(_), false) => {
                let s = self.toast.take().unwrap();
                self.last_toast_seq = 0;
                if let Some(ref pulse) = self.toast_pulse {
                    let _ = pulse.stop();
                }
                let anchor = toast_anchor_of(s.rect);
                let _ = s.glass.set_anchor(anchor.0, anchor.1);
                let (dx, dy) = corner_delta(s.rect);
                let out_dur = motion.notify_out();
                s.glass.corner_collapse_out(dx, dy, out_dur)?;
                self.leaving.push((s, None));
                // Keep the overlay window visible until the full reverse corner collapse finishes.
                if self.side == Side::Gone {
                    let end = Instant::now() + out_dur + Duration::from_millis(60);
                    self.hide_at = Some(self.hide_at.map_or(end, |cur| cur.max(end)));
                }
            }
            (None, false) => {}
        }
        // Phone Drop 3-ring GPU shockwave + luminous card bloom when a file or text arrives!
        if st.drop_shockwave_seq != self.last_drop_seq {
            self.last_drop_seq = st.drop_shockwave_seq;
            let shelf_bar = self.bar.iter().find(|(_, s)| s.what == What::Shelf).map(|(_, s)| (s.rect, What::Shelf, &s.glass));
            let shelf_pop = self.pop.as_ref().filter(|s| s.what == What::Shelf).map(|s| (s.rect, What::Shelf, &s.glass));
            let pill_bar = (self.m.id == st.main)
                .then(|| self.bar.iter().find(|(i, _)| *i == Island::Pill).map(|(_, s)| (s.rect, s.what.clone(), &s.glass)))
                .flatten();
            if let Some((target_r, what, glass)) = shelf_bar.or(shelf_pop).or(pill_bar) {
                if let Some(ref mut sw) = self.drop_shockwave {
                    let rad = views::radius(st, &what, target_r.h) * self.scale;
                    let _ = sw.trigger(&self.gfx, px(target_r, self.scale), rad, self.scale, st.pal.accent, st.pal.dark, motion.reduced);
                    let _ = sw.tick(&self.gfx, std::time::Instant::now());
                    let _ = glass.otp_pop(motion.notify());
                }
            }
        }
        // Keep the shockwave visual above newly inserted panels.
        if let Some(ref sw) = self.drop_shockwave {
            if let Ok(ch) = self.panels.Children() {
                let _ = ch.Remove(&sw.visual);
                let _ = ch.InsertAtTop(&sw.visual);
            }
        }
        self.haul(st, motion, shown.cargo.as_ref(), dirty)?;
        if self.cargo.is_none() {
            self.pictures(motion);
        }
        self.mask(st);
        Ok(true)
    }

    /// Advance the live `libraries.dev/waves` Distortion Wave frame; returns `true` while active.
    pub fn tick_drop_wave(&mut self, now: std::time::Instant) -> bool {
        self.drop_shockwave
            .as_mut()
            .is_some_and(|sw| sw.tick(&self.gfx, now).unwrap_or(false))
    }

    /// Whether a Distortion Wave animation is currently running on this screen.
    pub fn drop_wave_active(&self) -> bool {
        self.drop_shockwave.as_ref().is_some_and(DropShockwave::is_active)
    }

    /// The picture of a carried window, if any of it is on this screen.
    fn card(&self, c: &Cargo) -> Option<Rect> {
        let (x, y) = self.point(c.at.0 - self.m.x, c.at.1 - self.m.y);
        let (w, h) = views::widgets::PREVIEW;
        let r = rect(x - c.grip.0, y - c.grip.1, w, h);
        (r.right() > 0.0 && r.x < self.ctx.w && r.bottom() > 0.0 && r.y < self.ctx.h).then_some(r)
    }
    pub fn concerns(&self, c: &Cargo) -> bool {
        c.to.is_some_and(|l| l.monitor == self.m.id) || self.card(c).is_some()
    }
    /// The pointer moves with a window, or without one again. Screens next to each other each show
    /// their part of the picture.
    pub fn haul(&mut self, st: &State, motion: Motion, cargo: Option<&Cargo>, dirty: u32) -> Result<()> {
        if cargo.is_none() && self.cargo.is_none() && self.target.is_none() {
            return Ok(());
        }
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let size = (self.m.w as f32, self.m.h as f32);
        let card = cargo.and_then(|c| Some((What::Carried(c.win), self.card(c)?)));
        match (self.cargo.as_mut(), &card) {
            (Some(s), Some((what, r))) => s.update(&cx, what, *r, dirty, None)?,
            (None, Some((what, r))) => {
                // At once: it takes the place of what the pointer was on.
                let s = Surface::new(&cx, &self.style, size, what, *r, (0.0, 0.0))?;
                self.panels.Children()?.InsertAtTop(&s.glass.root)?;
                s.glass.show()?;
                self.cargo = Some(s);
            }
            (Some(_), None) => {
                let s = self.cargo.take().unwrap();
                s.glass.pop_out(motion.popover())?;
                self.leaving.push((s, None));
                self.thumbs.clear();
                self.thumbs_for.clear();
            }
            (None, None) => {}
        }
        if self.cargo.is_some() {
            self.thumbs_at = None;
            self.thumbs_for.clear();
            let list = self.wanted_pictures();
            self.thumbs.show(&list, 9.0 * self.scale);
        }

        let k = self.scale;
        let to = cargo.and_then(|c| c.to).filter(|l| l.monitor == self.m.id).map(|l| l.seen.offset(-self.m.x as f32, -self.m.y as f32).inset(3.0 * k, 3.0 * k));
        match (to, &self.target) {
            (Some(to), t) => {
                if t.is_none() {
                    let accent = st.pal.accent;
                    let f = [Frame::new(&self.gfx, size, (2.0 * k).round(), accent)?, Frame::new(&self.gfx, size, 0.0, accent.alpha(0.12))?];
                    for f in &f {
                        self.panels.Children()?.InsertAtBottom(&f.visual)?;
                    }
                    self.target = Some(f);
                }
                for f in self.target.iter().flatten() {
                    // It opens out of the picture.
                    if let (None, Some((_, r))) = (f.at(), &card) {
                        f.go(px(*r, k), 15.0 * k, None, motion.popover())?;
                    }
                    f.go(to, 11.0 * k, motion.follow(), motion.popover())?;
                }
            }
            (None, Some(t)) => {
                for f in t {
                    f.hide(motion.popover())?;
                }
            }
            (None, None) => {}
        }
        Ok(())
    }
    /// The open popover and what is between it and the edge, on the desktop.
    pub fn nest(&self, st: &State) -> Option<Rect> {
        let r = self.pop.as_ref()?.rect;
        let r = if st.cfg.bar.edge == Edge::Bottom { rect(r.x, r.y, r.w, self.ctx.h - r.y) } else { rect(r.x, 0.0, r.w, r.bottom()) };
        Some(px(r, self.scale).offset(self.m.x as f32, self.m.y as f32))
    }
    /// Drop the thumbnail composition device after a display or graphics reset and refresh any open preview.
    pub fn recover_thumbs(&mut self) {
        self.thumbs.recover();
        self.thumbs_for.clear();
        let list = self.wanted_pictures();
        if list.is_empty() {
            self.thumbs_at = None;
        } else {
            self.thumbs_for = list;
            self.thumbs_at = Some(Instant::now());
        }
    }
    /// Rebuild thumbnails only when their composition device has been lost.
    pub fn check_thumbs(&mut self) {
        if !self.thumbs.healthy() {
            self.recover_thumbs();
        }
    }
    /// Live pictures of windows belong to the compositor, not to our glass, so they are placed by hand. They
    /// cannot travel with it: they go when it sets out, and come when it is there.
    fn pictures(&mut self, motion: Motion) {
        let list = self.wanted_pictures();
        let now = Instant::now();
        let grown_left = self.bar.iter().filter(|(_, s)| !s.page.out.thumbs.is_empty()).map(|(_, s)| s.glass.left(now)).max().unwrap_or(Duration::ZERO);
        let there = self.pop.as_ref().map_or(grown_left, |s| s.glass.left(now).max(grown_left));
        let delay = if self.sheet.is_some() {
            // When the Coverflow switcher is already displaying thumbnails, update them immediately
            // on selection changes with zero 30ms lag.
            if self.thumbs.any(&list) { Duration::ZERO } else { motion.content_out() / 2 }
        } else {
            motion.popover().max(there)
        };
        match plan_thumbs(&list, self.thumbs.shows(&list), self.thumbs_at, &self.thumbs_for, now, delay) {
            ThumbPlan::Clear => {
                self.thumbs.clear();
                self.thumbs_at = None;
                self.thumbs_for.clear();
            }
            ThumbPlan::Shown => {
                self.thumbs_at = None;
                self.thumbs_for.clear();
            }
            ThumbPlan::Keep => {}
            ThumbPlan::Wait(at) => {
                if !self.thumbs.any(&list) {
                    // The windows of another app, whose panel this was a moment ago.
                    self.thumbs.clear();
                }
                if delay.is_zero() {
                    self.thumbs.show(&list, 9.0 * self.scale);
                    self.thumbs_at = None;
                    self.thumbs_for.clear();
                } else {
                    self.thumbs_for = list;
                    self.thumbs_at = Some(at);
                }
            }
        }
    }
    fn wanted_pictures(&self) -> Vec<Thumb> {
        let k = self.scale;
        let grown_bar = self.bar.iter().filter(|(_, s)| !matches!(s.what, What::Island(_))).map(|(_, s)| s);
        [&self.sheet, &self.pop, &self.cargo]
            .into_iter()
            .flatten()
            .chain(grown_bar)
            .flat_map(|s| {
                s.page.out.thumbs.iter().map(move |t| {
                    t.map_rect(
                        px(t.at.offset(s.rect.x, s.rect.y), k),
                        t.clip.map(|c| px(c.offset(s.rect.x, s.rect.y), k)),
                        t.radius * k,
                    )
                })
            })
            .collect()
    }

    /// Take clicks exactly where there is glass.
    fn mask(&mut self, st: &State) {
        let k = self.scale;
        let mut v: Vec<_> = vec![];
        if self.side != Side::Here && !self.kept_off {
            // A thread at the edge brings the bar back (both edges when split Top + Bottom!).
            let strip = (2.0 * k).round().max(2.0) as i32;
            if st.cfg.bar.has_split_edges() {
                v.push((0, 0, self.m.w, strip, 0));
                v.push((0, self.m.h - strip, self.m.w, self.m.h, 0));
            } else {
                let y = if st.cfg.bar.edge == Edge::Bottom { self.m.h - strip } else { 0 };
                v.push((0, y, self.m.w, y + strip, 0));
            }
        }
        let keep_live = st.cfg.alerts.keep_live_visible;
        let resting: Vec<Rect> = self.bar.iter().filter(|b| self.side.shows(b.0, keep_live) && matches!(b.1.what, What::Island(_))).map(|b| self.to_the_edge(st, b.0, b.1.rect)).collect();
        for r in resting {
            let r = px(r, k);
            v.push((r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32, 0));
        }
        for s in self.bar.iter().filter(|b| self.side.shows(b.0, keep_live)).map(|b| &b.1).chain([&self.pop, &self.sheet, &self.toast, &self.menu].into_iter().flatten()) {
            let r = px(s.rect, k);
            v.push((r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32, (views::radius(st, &s.what, s.rect.h) * k) as i32));
        }
        if v != self.region {
            let bounds = lumo_core::layout::input_bounds(&v, self.m.w, self.m.h);
            if bounds != self.input_bounds {
                win::place(self.input, self.m.x + bounds.0, self.m.y + bounds.1, bounds.2, bounds.3);
                self.input_bounds = bounds;
            }
            win::region(self.input, (bounds.0, bounds.1), &v);
            self.region = v;
        }
    }

    /// The part between the middle of an island and the edge of the screen. It belongs to the island
    /// too: the edge is easy to hit, and the pointer is there when it has called the bar. The button for the
    /// desktop has all of its corner.
    fn to_the_edge(&self, st: &State, i: Island, r: Rect) -> Rect {
        let corner = i == Island::ShowDesktop && r.right() > self.ctx.w - layout::MARGIN - 1.0;
        let r = if corner { rect(r.x, r.y, self.ctx.w - r.x, r.h) } else { r };
        match st.cfg.bar.edge_for(i) {
            Edge::Bottom => rect(r.x, r.cy(), r.w, self.ctx.h - r.cy()),
            Edge::Top => rect(r.x, 0.0, r.w, r.cy()),
        }
    }

    /// The places whose list changed under its chrome since anyone asked.
    pub fn swapped(&mut self) -> Vec<Slot> {
        let mut out = vec![];
        for (i, s) in &mut self.bar {
            if std::mem::take(&mut s.swapped) {
                out.push(Slot::Bar(*i));
            }
        }
        for (slot, s) in [(Slot::Pop, &mut self.pop), (Slot::Sheet, &mut self.sheet), (Slot::Toast, &mut self.toast), (Slot::Menu, &mut self.menu)] {
            if let Some(s) = s {
                if std::mem::take(&mut s.swapped) {
                    out.push(slot);
                }
            }
        }
        for s in [&mut self.tip, &mut self.cargo].into_iter().flatten() {
            s.swapped = false;
        }
        out
    }
    pub fn surface(&self, s: Slot) -> Option<&Surface> {
        match s {
            Slot::Menu => self.menu.as_ref(),
            Slot::Toast => self.toast.as_ref(),
            Slot::Sheet => self.sheet.as_ref(),
            Slot::Pop => self.pop.as_ref(),
            Slot::Bar(i) => self.bar.iter().find(|b| b.0 == i).map(|b| &b.1),
        }
    }
    /// Do something to a surface that may paint.
    pub fn with<R>(&mut self, st: &State, motion: Motion, s: Slot, f: impl FnOnce(&Cx, &mut Surface) -> R) -> Option<R> {
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let surface = match s {
            Slot::Menu => self.menu.as_mut(),
            Slot::Toast => self.toast.as_mut(),
            Slot::Sheet => self.sheet.as_mut(),
            Slot::Pop => self.pop.as_mut(),
            Slot::Bar(i) => self.bar.iter_mut().find(|b| b.0 == i).map(|b| &mut b.1),
        }?;
        Some(f(&cx, surface))
    }
    /// What is at a point, from the top layer down.
    pub fn hit(&self, st: &State, x: f32, y: f32) -> Option<(Slot, Option<Place>)> {
        let mut slots = vec![Slot::Menu, Slot::Toast, Slot::Sheet, Slot::Pop];
        // An open panel covers its neighbours.
        let keep_live = st.cfg.alerts.keep_live_visible;
        let (open, rest): (Vec<_>, Vec<_>) = self.bar.iter().filter(|b| self.side.shows(b.0, keep_live)).partition(|b| !matches!(b.1.what, What::Island(_)));
        slots.extend(open.into_iter().chain(rest).map(|b| Slot::Bar(b.0)));
        slots.into_iter().find_map(|s| {
            let f = self.surface(s)?;
            let below = || {
                let What::Island(i) = f.what else { return None };
                self.to_the_edge(st, i, f.rect).contains(x, y).then(|| ((x - f.rect.x).min(f.rect.w - 1.0), f.rect.h / 2.0))
            };
            let (lx, ly) = f.local(x, y).or_else(below)?;
            Some((s, f.page.hit(lx, ly)))
        })
    }
    pub fn spot(&self, s: Slot, p: Place) -> Option<(&Spot, Rect)> {
        let f = self.surface(s)?;
        Some((f.page.spot(p)?, f.page.place(p)?.offset(f.rect.x, f.rect.y)))
    }
    pub fn island(&self, i: Island) -> Option<Rect> {
        self.bar.iter().find(|b| b.0 == i).map(|b| b.1.rect)
    }

    /// The pointer is over the apps, at `x` in units of the interface, or no longer there.
    pub fn magnify(&self, x: Option<f32>, motion: Motion) {
        let left = self.island(Island::Apps).map_or(0.0, |r| r.x);
        let px_x = x.map(|x| (x - left) * self.scale);
        let strength_sp = if x.is_some() { motion.hover_glide() } else { motion.retreat() };
        let _ = self.lens.aim(px_x, motion.lens_follow(), strength_sp, motion.popover());
    }
    pub fn lens_to(&self, x: f32, motion: Motion) {
        let left = self.island(Island::Apps).map_or(0.0, |r| r.x);
        let _ = self.lens.aim(Some((x - left) * self.scale), motion.lens_follow(), motion.hover_glide(), motion.popover());
    }

    pub fn levels(&self, v: &[f32; 5], time: Duration) {
        for (_, s) in &self.bar {
            s.page.levels(v, time);
        }
    }
    pub fn has_wave(&self, keep_live: bool) -> bool {
        self.bar.iter().any(|b| self.side.shows(b.0, keep_live) && b.1.page.has_wave())
    }

    /// Send islands over the edge (`false`) or bring them back (`true`) in a smooth, coordinated,
    /// symmetrical wave radiating from the center of the bar (never random staggered jumping).
    fn carry(&self, st: &State, motion: Motion, _from: Option<f32>, which: impl Fn(Island) -> Option<bool>) -> Duration {
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let list: Vec<_> = self.bar.iter().filter_map(|(i, s)| Some((*i, s, &self.carriers.iter().find(|c| c.0 == *i)?.1, which(*i)?))).collect();
        if list.is_empty() {
            return Duration::ZERO;
        }
        let (min_x, max_x) = list.iter().fold((f32::MAX, f32::MIN), |(a, b), l| (a.min(l.1.rect.x), b.max(l.1.rect.right())));
        let center_x = if self.alone || min_x >= max_x { self.ctx.w * 0.5 } else { (min_x + max_x) * 0.5 };
        let reach = 46.0;
        let dist = |r: Rect| if self.alone { 0.0 } else { (r.cx() - center_x).abs() };
        let max_dist = list.iter().map(|l| dist(l.1.rect)).fold(1.0f32, f32::max);
        let mut longest = Duration::ZERO;
        let leave_fade = if motion.reduced {
            Duration::ZERO
        } else {
            motion.popover().mul_f32(1.45).max(Duration::from_millis(240))
        };
        for (i, s, c, on) in list {
            let dy = if st.cfg.bar.edge_for(i) == Edge::Bottom { reach } else { -reach } * self.scale;
            let d = dist(s.rect);
            let ratio = (d / max_dist).clamp(0.0, 1.0);
            // Subtle symmetrical bloom outward from center (never jarring wide shifts).
            let pull = if self.alone { 0.0 } else { ((center_x - s.rect.cx()) * 0.08).clamp(-36.0, 36.0) * self.scale };
            let _ = if on {
                let after = motion.center_wave(d);
                if i == Island::Apps {
                    let _ = s.page.emerge(&cx, center_x - s.rect.x, after);
                }
                c.enter(Away { x: pull, y: dy, scale: 0.88 }, motion.center_emerge(ratio), after, motion.content_out())
            } else {
                // Symmetrical outer-to-center tuck on retract.
                let after = motion.center_wave((max_dist - d) * 0.55);
                longest = longest.max(after);
                c.leave(Away { x: pull * 0.6, y: dy, scale: 0.90 }, motion.sink(), after, leave_fade)
            };
        }
        longest + sink_settle(motion)
    }

    /// Step aside, or come back. `from`: where along the bar the pointer is, if it is on this screen.
    pub fn step_aside(&mut self, st: &State, motion: Motion, side: Side, from: Option<f32>) {
        let was = std::mem::replace(&mut self.side, side);
        if was == side {
            if side != Side::Gone {
                self.hide_at = None;
            }
            return;
        }
        let keep_live = st.cfg.alerts.keep_live_visible;
        if side.shows(Island::Pill, keep_live) {
            let alone = side == Side::Pill;
            self.unseen |= !was.shows(Island::Pill, keep_live) && self.alone != alone;
            self.alone = alone;
        }
        if let Some((_, s)) = self.bar.iter_mut().find(|(i, _)| *i == Island::Ai) {
            let pulse = st.ai_status.any_working
                && !motion.reduced
                && side.shows(Island::Ai, keep_live)
                && matches!(s.what, What::Island(Island::Ai));
            let _ = s.set_working_pulse(pulse);
        }
        let time = self.carry(st, motion, from, |i| Some(side.shows(i, keep_live)).filter(|on| *on != was.shows(i, keep_live)));
        if side == Side::Gone {
            // Wait for BOTH bar islands (true carrier sink settle >= 440ms) AND any leaving
            // corner-collapsing toast / window morph / clip drop before hiding `self.show`!
            let bar_end = Instant::now() + time + Duration::from_millis(60);
            let leave_end = self
                .leaving
                .iter()
                .filter_map(|(s, _)| s.glass.fade_until())
                .chain(self.fading_drags.iter().map(|(_, t)| *t))
                .chain(self.window_morphs.iter().map(|(_, t)| *t))
                .chain(self.clip_drops.iter().map(|(_, t)| *t))
                .max()
                .map(|t| t + Duration::from_millis(60));
            let until = leave_end.map_or(bar_end, |l| l.max(bar_end));
            self.hide_at = Some(self.hide_at.map_or(until, |cur| cur.max(until)));
            if !self.kept_off {
                win::raise(self.input);
            }
        } else {
            // Always cancel any stale `hide_at` whenever the overlay is NOT `Side::Gone`.
            self.hide_at = None;
            if was == Side::Gone {
                self.wake();
            }
        }
        self.mask(st);
    }
    fn wake(&mut self) {
        self.hide_at = None;
        win::visible(self.show, true);
        win::raise(self.show);
        win::raise(self.input);
    }
    /// Leave the edge to what is full screen: neither the pointer nor clicks end up with us there.
    pub fn keep_off(&mut self, st: &State, on: bool) {
        if std::mem::replace(&mut self.kept_off, on) != on {
            self.mask(st);
        }
    }
    /// An island rises subtly to meet the pointer (calm, poised hover — zero blue glow).
    pub fn lift(&self, st: &State, i: Island, up: bool, motion: Motion) {
        let Some(s) = self.surface(Slot::Bar(i)).filter(|s| i != Island::Apps && (!up || matches!(s.what, What::Island(_)))) else { return };
        let dy = if st.cfg.bar.edge_for(i) == Edge::Bottom { -2.0 } else { 2.0 } * self.scale;
        let boost = if up && !motion.reduced && st.cfg.bar.venom { 1.012 } else { 1.0 };
        let _ = s.glass.hover_lift(if up && !motion.reduced { dy.round() } else { 0.0 }, boost, motion.follow());
    }
    /// Would something of this size show here, with the pointer there on the desktop?
    pub fn touches(&self, (w, h): (f32, f32), at: (i32, i32)) -> bool {
        // As it leans, it takes a little more.
        let (x, y, r) = (at.0 - self.m.x, at.1 - self.m.y, (w.max(h) * self.scale) as i32 + 40);
        x > -r && x < self.m.w + r && y > -r && y < self.m.h + r
    }
    /// Something of the stash hangs on the pointer. Screens next to each other show their part of it.
    pub fn hold(&mut self, motion: Motion, b: &Bitmap, size: (f32, f32), at: (i32, i32), lean: f32) -> Result<()> {
        let k = self.scale;
        if self.held.is_none() {
            if !self.touches(size, at) {
                return Ok(());
            }
            let (w, h) = ((size.0 * k).round(), (size.1 * k).round());
            // By its lower part, so that the place it goes to can be seen.
            let v = Held::new(&self.gfx, b, (w, h), (w / 2.0, h * 0.86), k, motion.follow())?;
            self.panels.Children()?.InsertAtTop(&v.root)?;
            self.held = Some(v);
            // Over windows that stay on top as well.
            self.raise();
        }
        let v = self.held.as_ref().unwrap();
        v.at((at.0 - self.m.x) as f32, (at.1 - self.m.y) as f32)?;
        v.lean(lean, motion.swing())
    }
    /// The button is up. What was held goes into the program below, or is gone at once.
    pub fn let_go(&mut self, motion: Motion, gently: bool) {
        let Some(v) = self.held.take() else { return };
        let time = if gently { motion.popover() } else { Duration::ZERO };
        if !time.is_zero() {
            let _ = v.leave(motion.retreat(), time);
        }
        self.fading_drags.push((v.root, Instant::now() + time));
    }
    pub fn end_flight(&mut self) -> bool {
        let Some(v) = self.shot_flight.take() else { return false };
        let _ = self.panels.Children().and_then(|c| c.Remove(&v));
        true
    }
    /// The picture of a cancelled screenshot drag returns smoothly to the screenshot notification card.
    pub fn fly(&mut self, st: &State, motion: Motion, f: &Flight) -> Option<Duration> {
        let time = motion.flight();
        if time.is_zero() {
            return None;
        }
        let (b, at) = (&f.picture, f.at);
        let k = self.scale;
        let target_rect = if st.standalone_toast().is_some_and(|t| t.shot_id.is_some()) {
            let toast = self.toast.as_ref()?.rect;
            rect(toast.x + 12.0, toast.y + 12.0, 56.0, 56.0)
        } else {
            return None;
        };
        let to = px(target_rect, k);
        // As large as the pointer can hold, and all of it on the screen.
        let w = (f.width * k).min(self.m.w as f32 / 3.0);
        let h = w * to.h / to.w;
        let on = |at: i32, size: f32, all: i32| (at as f32 - size / 2.0).clamp(12.0 * k, (all as f32 - size - 12.0 * k).max(12.0 * k));
        let from = rect(on(at.0 - self.m.x, w, self.m.w), on(at.1 - self.m.y, h, self.m.h), w, h);
        let v = lumo_compose::play::fly(&self.gfx, b, k, from, to, views::bar::SHOT_ROUND * k, f.fresh, time).ok()?;
        self.panels.Children().and_then(|c| c.InsertAtTop(&v)).ok()?;
        self.shot_flight = Some(v);
        Some(time)
    }
    /// Physical local rectangle (relative to this monitor) of an app's taskbar icon on `Island::Apps`.
    pub fn app_icon_rect(&self, app_id: &str) -> Option<Rect> {
        let s = self.surface(Slot::Bar(Island::Apps))?;
        let local = s
            .page
            .out
            .sprites
            .iter()
            .find(|sp| sp.key == app_id)
            .map(|sp| sp.r)
            .or_else(|| s.page.out.spots.iter().find(|sp| matches!(&sp.act, Act::App(id) if id == app_id)).map(|sp| sp.r))?;
        Some(px(local.offset(s.rect.x, s.rect.y), self.scale))
    }
    /// Launch a GPU-composited smooth window collapse-to-icon (`opening = false`) or open-from-icon
    /// (`opening = true`) flight on this monitor. Auto-cleans its visual immediately on completion.
    #[allow(clippy::too_many_arguments)]
    pub fn animate_window(
        &mut self,
        shot: Option<&Bitmap>,
        icon: Option<&Bitmap>,
        bg: lumo_core::color::Color,
        win_desktop: Rect,
        icon_local: Rect,
        opening: bool,
        motion: Motion,
    ) -> Option<Duration> {
        let time = motion.window_anim();
        if time.is_zero() {
            return None;
        }
        let win_local = win_desktop.offset(-(self.m.x as f32), -(self.m.y as f32));
        let (from, to) = if opening { (icon_local, win_local) } else { (win_local, icon_local) };
        if from.w < 4.0 || from.h < 4.0 || to.w < 4.0 || to.h < 4.0 {
            return None;
        }
        // Keep at most 2 concurrent window morphs so transient VRAM/RAM stays minimal (< 1.2 MB).
        while self.window_morphs.len() >= 2 {
            let (mut old, _) = self.window_morphs.remove(0);
            let _ = self.panels.Children().and_then(|c| c.Remove(&old.visual));
            old.release();
        }
        let morph = WindowMorph::new(&self.gfx, shot, icon, bg, self.scale, from, to, opening, motion.window_morph(), time).ok()?;
        self.panels.Children().and_then(|c| c.InsertAtTop(&morph.visual)).ok()?;
        let done = Instant::now() + time + Duration::from_millis(35);
        self.window_morphs.push((morph, done));
        // If auto-hide currently has the overlay window hidden, wake it briefly for the flight!
        if self.side == Side::Gone {
            self.wake();
            let hide_after = done + Duration::from_millis(40);
            self.hide_at = Some(self.hide_at.map_or(hide_after, |cur| cur.max(hide_after)));
        }
        Some(time)
    }
    /// Launch a GPU-composited curved clipboard copy-droplet flight from `origin_desktop`
    /// straight into the receiving bar island (Clipboard button if visible, else `Island::Pill`).
    /// Returns `(receiving_island, flight_duration)` so the caller can fire `absorb_pulse` on landing.
    pub fn launch_clip_drop(
        &mut self,
        origin_desktop: (i32, i32),
        kind: ClipDropKind<'_>,
        st: &State,
        motion: Motion,
    ) -> Option<(Island, Duration)> {
        let time = motion.clip_drop();
        if time.is_zero() {
            return None;
        }
        // Locate exact Clipboard button spot on any visible bar island first, else Pill / Apps / first island.
        let keep_live = st.cfg.alerts.keep_live_visible;
        let spot_target = self.bar.iter().filter(|(i, _)| self.side.shows(*i, keep_live)).find_map(|(i, s)| {
            s.page
                .out
                .spots
                .iter()
                .find(|sp| matches!(sp.act, Act::Toggle(What::Clips) | Act::Open(What::Clips)))
                .map(|sp| (*i, sp.r.offset(s.rect.x, s.rect.y)))
        });
        let (island, target_dip) = spot_target
            .or_else(|| self.island(Island::Pill).map(|r| (Island::Pill, r)))
            .or_else(|| self.island(Island::Apps).map(|r| (Island::Apps, r)))
            .or_else(|| self.bar.first().map(|(i, s)| (*i, s.rect)))?;
        let to_px = px(target_dip, self.scale).center_point();
        let pad = 24.0 * self.scale;
        let from_px = (
            ((origin_desktop.0 - self.m.x) as f32).clamp(pad, (self.m.w as f32 - pad).max(pad)),
            ((origin_desktop.1 - self.m.y) as f32).clamp(pad, (self.m.h as f32 - pad).max(pad)),
        );
        // Cap at <= 2 concurrent clip droplets to keep RAM strictly minimal.
        while self.clip_drops.len() >= 2 {
            let (mut old, _) = self.clip_drops.remove(0);
            let _ = self.panels.Children().and_then(|c| c.Remove(&old.visual));
            old.release();
        }
        let pal = st.palette_for(&What::Island(island));
        let drop = ClipDrop::new(&self.gfx, from_px, to_px, self.scale, pal.solid, pal.text, pal.accent, kind, motion.panel(), time).ok()?;
        self.panels.Children().and_then(|c| c.InsertAtTop(&drop.visual)).ok()?;
        let done = Instant::now() + time + Duration::from_millis(40);
        self.clip_drops.push((drop, done));
        if self.side == Side::Gone {
            self.wake();
            let hide_after = done + Duration::from_millis(50);
            self.hide_at = Some(self.hide_at.map_or(hide_after, |cur| cur.max(hide_after)));
        }
        Some((island, time))
    }

    /// Play a tactile `1.0 -> 1.055 -> 1.0` absorption pulse on the bar island receiving a copied clip.
    pub fn absorb_pulse(&self, island: Island, motion: Motion) {
        if motion.reduced {
            return;
        }
        if let Some(s) = self.surface(Slot::Bar(island)) {
            if let Ok(vis) = s.glass.root.cast::<Visual>() {
                let _ = play::island_absorb_pulse(&vis, motion.panel());
            }
        }
    }

    /// Something has landed in an island: it gives way for a moment.
    pub fn land(&self, i: Island, motion: Motion, keep_live: bool) {
        if let Some(s) = self.surface(Slot::Bar(i)).filter(|_| !motion.reduced && self.side.shows(i, keep_live)) {
            let _ = s.glass.press(true, None).and_then(|_| s.glass.press(false, motion.bounce()));
        }
    }
    /// For games: not even the thread at the edge stays.
    pub fn vanish(&self, gone: bool) {
        win::visible(self.input, !gone);
    }

    /// Finish what was scheduled. Returns when to look again.
    /// True while any surface transition, toast, window morph, clip drop, or drag fade is active.
    pub fn is_animating(&self) -> bool {
        !self.leaving.is_empty()
            || !self.window_morphs.is_empty()
            || !self.clip_drops.is_empty()
            || !self.fading_drags.is_empty()
            || self.toast.is_some()
    }
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        let mut soon = |t: Option<Instant>| {
            if let Some(t) = t {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        };
        for s in self.bar.iter_mut().map(|b| &mut b.1).chain([&mut self.pop, &mut self.sheet, &mut self.toast, &mut self.menu, &mut self.tip, &mut self.cargo].into_iter().flatten()) {
            soon(s.tick(now));
        }
        self.leaving.retain_mut(|(s, c)| {
            let t = s.tick(now);
            soon(t);
            // A surface on its way out lives until its glass is hidden.
            let keep = s.glass.leaving();
            if !keep {
                let _ = match c {
                    Some(c) => self.bars.Children().and_then(|k| k.Remove(&c.visual)),
                    None => self.panels.Children().and_then(|k| k.Remove(&s.glass.root)),
                };
            }
            keep
        });
        if self.thumbs_at.is_some_and(|t| now >= t) {
            self.thumbs_at = None;
            self.thumbs_for.clear();
            let list = self.wanted_pictures();
            self.thumbs.show(&list, 9.0 * self.scale);
        }
        soon(self.thumbs_at);
        let panels = &self.panels;
        self.fading_drags.retain(|(v, t)| {
            if now >= *t {
                let _ = panels.Children().and_then(|c| c.Remove(v));
            }
            now < *t
        });
        soon(self.fading_drags.iter().map(|f| f.1).min());
        self.window_morphs.retain_mut(|(m, t)| {
            if now >= *t {
                let _ = panels.Children().and_then(|c| c.Remove(&m.visual));
                m.release();
            }
            now < *t
        });
        soon(self.window_morphs.iter().map(|m| m.1).min());
        self.clip_drops.retain_mut(|(d, t)| {
            if now >= *t {
                let _ = panels.Children().and_then(|c| c.Remove(&d.visual));
                d.release();
            }
            now < *t
        });
        soon(self.clip_drops.iter().map(|d| d.1).min());
        if self.hide_at.is_some_and(|t| now >= t) {
            if self.side != Side::Gone {
                self.hide_at = None;
            } else if !self.leaving.is_empty() || !self.fading_drags.is_empty() || !self.window_morphs.is_empty() || !self.clip_drops.is_empty() {
                let defer = self
                    .leaving
                    .iter()
                    .filter_map(|(s, _)| s.glass.fade_until())
                    .chain(self.fading_drags.iter().map(|(_, t)| *t))
                    .chain(self.window_morphs.iter().map(|(_, t)| *t))
                    .chain(self.clip_drops.iter().map(|(_, t)| *t))
                    .max()
                    .map(|t| t + Duration::from_millis(40))
                    .unwrap_or(now + Duration::from_millis(60));
                self.hide_at = Some(defer.max(now + Duration::from_millis(40)));
            } else {
                self.hide_at = None;
                win::visible(self.show, false);
            }
        }
        soon(self.hide_at);
        next
    }
    pub fn raise(&self) {
        if self.side != Side::Gone {
            win::raise(self.show);
            win::raise(self.input);
        } else if !self.kept_off {
            win::raise(self.input);
        }
    }
    /// Temporarily drop out of `HWND_TOPMOST` (e.g. behind Snipping Tool overlay) and restore cleanly.
    pub fn set_topmost(&self, topmost: bool) {
        win::set_topmost(self.show, topmost);
        win::set_topmost(self.input, topmost);
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        for (mut m, _) in self.window_morphs.drain(..) {
            let _ = self.panels.Children().and_then(|c| c.Remove(&m.visual));
            m.release();
        }
        for (mut d, _) in self.clip_drops.drain(..) {
            let _ = self.panels.Children().and_then(|c| c.Remove(&d.visual));
            d.release();
        }
        self.thumbs.clear();
        self.strip = None;
        crate::uia::forget(self.input);
        crate::drop::refuse(self.input);
        win::destroy(self.input);
        win::destroy(self.show);
    }
}

/// True carrier sink settle duration so the overlay window NEVER hides mid-slide-out.
pub fn sink_settle(motion: Motion) -> Duration {
    if motion.reduced {
        return Duration::ZERO;
    }
    let spring_settle = motion.sink().map_or(Duration::ZERO, |s| Duration::from_secs_f32(s.settle(0.005)));
    spring_settle.max(motion.popover()).max(Duration::from_millis(440))
}

#[derive(Debug, PartialEq)]
enum ThumbPlan {
    Clear,
    Shown,
    Keep,
    Wait(Instant),
}

/// Decide whether live window previews need a new reveal timer. Repeated refreshes while a popover
/// is still opening must keep the first deadline instead of pushing it forward indefinitely.
fn plan_thumbs(list: &[Thumb], shown: bool, pending_at: Option<Instant>, pending_for: &[Thumb], now: Instant, delay: Duration) -> ThumbPlan {
    if list.is_empty() {
        return ThumbPlan::Clear;
    }
    if shown {
        return ThumbPlan::Shown;
    }
    if pending_at.is_some() && pending_for == list {
        return ThumbPlan::Keep;
    }
    ThumbPlan::Wait(now + delay)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refreshes_do_not_starve_pending_window_previews() {
        let t0 = Instant::now();
        let delay = Duration::from_millis(180);
        let a = [Thumb::new(1, rect(10.0, 20.0, 160.0, 90.0))];
        let b = [Thumb::new(2, rect(10.0, 20.0, 160.0, 90.0))];

        assert_eq!(plan_thumbs(&a, false, None, &[], t0, delay), ThumbPlan::Wait(t0 + delay));
        // Another refresh arrives before the reveal deadline: keep the original deadline.
        assert_eq!(plan_thumbs(&a, false, Some(t0 + delay), &a, t0 + Duration::from_millis(80), delay), ThumbPlan::Keep);
        // Once shown on a healthy device, no extra timer is armed.
        assert_eq!(plan_thumbs(&a, true, None, &[], t0 + delay, delay), ThumbPlan::Shown);
        // Switching to another app reschedules for the new target.
        assert_eq!(plan_thumbs(&b, false, Some(t0 + delay), &a, t0 + Duration::from_millis(100), delay), ThumbPlan::Wait(t0 + Duration::from_millis(100) + delay));
        // If the preview device is lost (`shown == false`), a refresh schedules recovery immediately.
        assert_eq!(plan_thumbs(&a, false, None, &[], t0 + Duration::from_secs(5), delay), ThumbPlan::Wait(t0 + Duration::from_secs(5) + delay));
        assert_eq!(plan_thumbs(&[], false, Some(t0 + delay), &a, t0, delay), ThumbPlan::Clear);
    }
    #[test]
    fn floating_panels_leave_their_islands_in_place() {
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        // Classic default (`center_start = false`): Start morphs cleanly from middle Island::Pill
        // (falling back to Island::Apps ONLY if Island::Pill is removed from bar.order).
        assert!(!st.cfg.bar.center_start);
        assert_eq!(grows_from(&st, &What::Start), Some(Island::Pill));
        st.cfg.bar.order.retain(|i| *i != Island::Pill);
        assert_eq!(grows_from(&st, &What::Start), Some(Island::Apps));
        st.cfg.bar.order.insert(1, Island::Pill);
        st.cfg.bar.center_start = true;
        assert_eq!(grows_from(&st, &What::Start), None);
        st.cfg.bar.center_start = false;
        for floating in [false, true, false] {
            st.cfg.bar.floating_panels = floating;
            assert_eq!(grows_from(&st, &What::Start), (!floating).then_some(Island::Pill));
            for what in [What::Home, What::Tools, What::Clips, What::Code, What::Shot, What::DropPreview, What::Update, What::Changelog, What::Widget(Island::Memory)] {
                assert_eq!(grows_from(&st, &what), (!floating).then_some(Island::Pill));
            }
            assert_eq!(grows_from(&st, &What::Notifications), (!floating).then_some(Island::Clock));
            assert_eq!(grows_from(&st, &What::Quick(Quick::Main)), (!floating).then_some(Island::Status));
            assert_eq!(grows_from(&st, &What::Background), (!floating).then_some(Island::Status));
            assert_eq!(grows_from(&st, &What::Widget(Island::Apps)), None);
        }
    }
    #[test]
    fn the_bar_leaves_only_when_nobody_needs_it() {
        let away = Scene { away: true, ..Default::default() };
        assert_eq!(Side::of(Scene { news: true, middle: true, ..Default::default() }), Side::Here);
        assert_eq!(Side::of(away), Side::Gone);
        assert_eq!(Side::of(Scene { revealed: true, ..away }), Side::Here);
        assert_eq!(Side::of(Scene { used: true, news: true, ..away }), Side::Here);
        assert_eq!(Side::of(Scene { news: true, middle: true, ..away }), Side::Pill);
        assert_eq!(Side::of(Scene { live: true, ..away }), Side::Live);
        assert_eq!(Side::of(Scene { middle: true, ..away }), Side::Panel);
        assert!(Side::Pill.shows(Island::Pill, false) && !Side::Pill.shows(Island::Apps, false) && !Side::Pill.shows(Island::Activity, false));
        assert!(Side::Pill.shows(Island::Activity, true));
        // Solo floating Live Activity (`Side::Live`) shows ONLY `Island::Activity` and hides `Pill`/`Apps`/`Clock`/`Status`/`Ai`!
        assert!(Side::Live.shows(Island::Activity, true));
        for hidden in [Island::Pill, Island::Apps, Island::Clock, Island::Status, Island::Ai] {
            assert!(!Side::Live.shows(hidden, true), "Side::Live must hide {hidden:?}");
        }
        // In-place `panel_anchor` preserves the owning island for subpanels (`Vault`, `Accounts`, `Shelf`, `Voice`).
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        assert!(in_the_middle(&st, &What::Accounts));
        st.panel_anchor = Some(Island::Pill);
        assert!(!in_the_middle(&st, &What::Accounts));
        assert_eq!(panel_owner(&st, &What::Accounts), Some(Island::Pill));
        assert_eq!(panel_owner(&st, &What::Vault), Some(Island::Pill));
        assert_eq!(panel_owner(&st, &What::Voice), Some(Island::Pill));
        assert_eq!(panel_owner(&st, &What::Shelf), Some(Island::Pill));
    }
    #[test]
    fn carrier_sink_settle_never_hides_bar_mid_slide() {
        let fluid = Motion::default();
        assert!(sink_settle(fluid) >= Duration::from_millis(440), "sink settle must be >= 440ms, got {:?}", sink_settle(fluid));
        let reduced = Motion { reduced: true, ..Default::default() };
        assert_eq!(sink_settle(reduced), Duration::ZERO);
    }
}
