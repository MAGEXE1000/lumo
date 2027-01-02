//! A piece of glass together with what is in it. Painting happens only here; everything that
//! moves is handed to the compositor.
use crate::state::{Field, State, What};
use crate::ui::{draw_slider_overlay, draw_sprite, Ctx, Drawn, Out, Spot, Sprite, Ui};
use crate::views;
use lumo_compose::glass::{fade, go, scale, zoom};
use lumo_compose::parts::{enter_visual, glide, soft_edges, AiOrbitRing, AiThinkingDots, Caret, Countdown, Frame, Lens, Marquee, MoonFill, RingGauge, SliderBar, TabPill, Wave, WavyBar};
use lumo_compose::play;
use lumo_compose::{DustVanish, Entrance, Gfx, Glass, GlassStyle, Layer, Shape};
use lumo_core::color::Color;
use lumo_core::config::Edge;
use lumo_core::{rect, Rect};
use lumo_motion::{Motion, ScrollSpring, Spring};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

/// What painting needs to know.
pub struct Cx<'a> {
    pub gfx: &'a Rc<Gfx>,
    pub st: &'a State,
    pub motion: Motion,
    pub ctx: Ctx,
    pub scale: f32,
    pub lens: &'a Lens,
}

const TILE: f32 = 280.0;
/// Closest two card-gap cuts may sit (DIP): thinner slivers are not worth a layer of their own.
const MIN_CUT_GAP: f32 = 28.0;
/// Most cuts a panel / body may get (`<= 8` layers).
const MAX_CUTS: usize = 7;
/// Tallest content (DIP) a body may cut along its card gaps; beyond that it scrolls in plain tiles.
const MAX_CUT_TOTAL: f32 = 1400.0;

/// Turn the card-gap `breaks` a view declared (`Ui::section_break`, DIPs) into whole-pixel cuts
/// strictly inside `(0, total_px)`, sorted, at least `MIN_CUT_GAP` apart and at most `MAX_CUTS`.
/// Returns PHYSICAL pixels, so every cut is a pixel two layers can meet on without sharing it.
fn snap_cuts(breaks: &[f32], total_px: f32, k: f32) -> Vec<f32> {
    let gap = (MIN_CUT_GAP * k).ceil();
    let mut px: Vec<f32> = breaks.iter().filter(|b| b.is_finite()).map(|b| (b * k).round()).collect();
    px.sort_by(f32::total_cmp);
    let mut out: Vec<f32> = Vec::new();
    for c in px {
        let prev = out.last().copied().unwrap_or(0.0);
        if c - prev >= gap && total_px - c >= gap && out.len() < MAX_CUTS {
            out.push(c);
        }
    }
    out
}

/// Strip `i` of a body cut along `cuts` (DIPs, each a whole pixel; empty = uniform `TILE` strips).
/// Strips meet on a shared whole pixel exactly like the uniform ones do.
fn strip_at(cuts: &[f32], i: i32, total: f32, k: f32) -> (f32, f32) {
    if cuts.is_empty() {
        return strip(i, total, k);
    }
    let i = i.max(0) as usize;
    let y0 = if i == 0 { 0.0 } else { cuts.get(i - 1).copied().unwrap_or(total) };
    match cuts.get(i) {
        Some(&y1) => (y0, (y1 - y0 - 0.01 / k).max(1.0)),
        None => (y0, (total - y0).max(1.0)),
    }
}
/// Where strip `i` begins and how high it is. It ends on a whole pixel, or two strips would share one,
/// and what is translucent would show a line there.
fn strip(i: i32, total: f32, k: f32) -> (f32, f32) {
    let tile = tile(k);
    let y = i as f32 * tile;
    // A hair less than whole pixels, as layers round up.
    (y, (tile - 0.01 / k).min(total - y).max(1.0))
}
fn tile(k: f32) -> f32 {
    (TILE * k).round() / k
}

pub fn px(r: Rect, k: f32) -> Rect {
    let (x, y) = ((r.x * k).round(), (r.y * k).round());
    rect(x, y, (r.right() * k).round() - x, (r.bottom() * k).round() - y)
}

/// One of the clickable places of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Chrome(usize),
    Body(usize),
}

/// The scrolled part. It is painted in strips, and only the ones near the view exist.
struct Body {
    clip: ContainerVisual,
    scroller: ContainerVisual,
    /// Dedicated underlay container strictly BELOW `strips_host` so GPU `TabPill` glides under crisp D2D text.
    sprites_under: ContainerVisual,
    strips_host: ContainerVisual,
    sprites_host: ContainerVisual,
    strips: BTreeMap<i32, Layer>,
    /// Per-strip view declarations kept in sync with `strips` and merged into `out` so a multi-strip
    /// scrollable body (`total > TILE`) NEVER overwrites/drops spots or sprites from earlier strips.
    strip_outs: BTreeMap<i32, Out>,
    sprites: HashMap<String, Live>,
    gone: Vec<(ContainerVisual, Visual, Instant)>,
    dust: Vec<(ContainerVisual, DustVanish, Instant)>,
    hover: Frame,
    ring: Option<Frame>,
    focus: Option<Frame>,
    caret: Option<Caret>,
    thumb: SpriteVisual,
    area: Rect,
    total: f32,
    scroll: ScrollSpring,
    /// Last painted `(from, to)` strip index range so wheel ticks inside painted strips skip D2D repaint.
    last_range: Option<(i32, i32)>,
    /// Last time the scrollbar thumb fade animation was restarted (throttled for 120Hz touchpads).
    thumb_fade_at: Option<Instant>,
    /// Becomes `true` after the first paint so scroll-revealed strips don't replay open entrance bounces.
    entered: bool,
    /// Enable staggered GPU band cascade on first paint (disabled during horizontal deck swipes).
    cascade: bool,
    /// Starting band index so `Body` strips stagger smoothly right after the chrome header band.
    cascade_base: usize,
    /// Card-gap cuts (DIP, whole pixels) that strips follow so a card is never torn across two strips
    /// while they bounce in; empty = uniform `TILE` strips.
    cuts: Vec<f32>,
    /// The first paint has already looked for card gaps.
    probed: bool,
    out: Out,
}

/// Merge per-strip `Out` declarations in ascending strip order into one unified `Out`,
/// preserving every unique `Spot`, `Sprite`, `Edit`, and `Thumb` across all active strips
/// while deduplicating items emitted by multiple strips.
fn merge_strip_outs(strip_outs: &BTreeMap<i32, Out>) -> Out {
    let mut merged = Out::default();
    let mut seen_spots = std::collections::HashSet::<(i32, i32, i32, i32, String)>::new();
    let mut sprite_idx = HashMap::<String, usize>::new();
    let mut seen_edits = std::collections::HashSet::<Field>::new();
    let mut seen_thumbs = std::collections::HashSet::<isize>::new();

    for so in strip_outs.values() {
        for spot in &so.spots {
            let key = (
                (spot.r.x * 4.0).round() as i32,
                (spot.r.y * 4.0).round() as i32,
                (spot.r.w * 4.0).round() as i32,
                (spot.r.h * 4.0).round() as i32,
                spot.label.clone(),
            );
            if seen_spots.insert(key) {
                merged.spots.push(spot.clone());
            }
        }
        for sprite in &so.sprites {
            if let Some(&idx) = sprite_idx.get(&sprite.key) {
                merged.sprites[idx] = sprite.clone();
            } else {
                sprite_idx.insert(sprite.key.clone(), merged.sprites.len());
                merged.sprites.push(sprite.clone());
            }
        }
        for edit in &so.edits {
            if seen_edits.insert(edit.0) {
                merged.edits.push(*edit);
            }
        }
        for thumb in &so.thumbs {
            if seen_thumbs.insert(thumb.source) {
                merged.thumbs.push(*thumb);
            }
        }
        if so.ring.is_some() {
            merged.ring = so.ring;
        }
        if so.caret.is_some() {
            merged.caret = so.caret;
        }
        if so.wave.is_some() {
            merged.wave = so.wave;
        }
        if so.countdown.is_some() {
            merged.countdown = so.countdown;
        }
        if so.marquee.is_some() {
            merged.marquee.clone_from(&so.marquee);
        }
        if merged.entrance.is_none() && so.entrance.is_some() {
            merged.entrance = so.entrance;
        }
        if so.auto_scroll_y.is_some() {
            merged.auto_scroll_y = so.auto_scroll_y;
        }
    }
    merged
}

impl Body {
    fn new(cx: &Cx, host: &ContainerVisual, area: Rect, total: f32) -> Result<Body> {
        let c = &cx.gfx.compositor;
        let k = cx.scale;
        let a = px(area, k);
        let clip = c.CreateContainerVisual()?;
        clip.SetOffset(Vector3 { X: a.x, Y: a.y, Z: 0.0 })?;
        clip.SetSize(Vector2 { X: a.w, Y: a.h })?;
        clip.SetClip(&c.CreateInsetClip()?)?;
        let scroller = c.CreateContainerVisual()?;
        clip.Children()?.InsertAtTop(&scroller)?;
        let sprites_under = c.CreateContainerVisual()?;
        scroller.Children()?.InsertAtTop(&sprites_under)?;
        let strips_host = c.CreateContainerVisual()?;
        scroller.Children()?.InsertAtTop(&strips_host)?;
        let sprites_host = c.CreateContainerVisual()?;
        scroller.Children()?.InsertAtTop(&sprites_host)?;
        let hover = Frame::new(cx.gfx, (a.w, total * k), 0.0, cx.st.pal.glow)?;
        scroller.Children()?.InsertAtTop(&hover.visual)?;
        let thumb = c.CreateSpriteVisual()?;
        thumb.SetBrush(&c.CreateColorBrushWithColor(lumo_compose::glass::ui_color(cx.st.pal.faint))?)?;
        thumb.SetOpacity(0.0)?;
        clip.Children()?.InsertAtTop(&thumb)?;
        host.Children()?.InsertAtTop(&clip)?;
        let max_scroll = (total - area.h).max(0.0);
        Ok(Body {
            clip,
            scroller,
            sprites_under,
            strips_host,
            sprites_host,
            strips: BTreeMap::new(),
            strip_outs: BTreeMap::new(),
            sprites: HashMap::new(),
            gone: vec![],
            dust: vec![],
            hover,
            ring: None,
            focus: None,
            caret: None,
            thumb,
            area,
            total,
            scroll: ScrollSpring::new(0.0, max_scroll),
            last_range: None,
            thumb_fade_at: None,
            entered: false,
            cascade: true,
            cascade_base: 1,
            cuts: Vec::new(),
            probed: false,
            out: Out::default(),
        })
    }
    fn scroll_pos(&self) -> f32 {
        self.scroll.target()
    }
    fn last_strip(&self, k: f32) -> i32 {
        if self.cuts.is_empty() {
            ((self.total / tile(k)).ceil() as i32 - 1).max(0)
        } else {
            self.cuts.len() as i32
        }
    }
    /// Run the body view once on a short-lived scrap layer (nothing visible, released at once) just to
    /// learn where its cards leave gaps, and cut the strips there.
    fn probe_cuts(&mut self, cx: &Cx, w: &What) -> Result<()> {
        if matches!(w, What::Tasks) {
            return Ok(());
        }
        let k = cx.scale;
        let pal = cx.st.palette_for(w);
        let mut breaks = Vec::new();
        let scrap = cx.gfx.layer()?;
        let drawn = scrap.paint(1.0, 1.0, 1.0, |p| {
            p.inner(rect(0.0, 0.0, self.area.w, self.total), |p| {
                let mut ui = Ui::with_palette(p, cx.st, cx.ctx, pal);
                views::body(&mut ui, w);
                breaks = ui.out.breaks;
            })
        });
        scrap.release();
        drawn?;
        self.cuts = snap_cuts(&breaks, self.total * k, k).into_iter().map(|c| c / k).collect();
        Ok(())
    }
    fn strip_range(&self, k: f32) -> (i32, i32) {
        let tile = tile(k);
        let cur = self.scroll.value(Instant::now());
        let tgt = self.scroll.target();
        let lo_pos = cur.min(tgt);
        let hi_pos = cur.max(tgt);
        let last = self.last_strip(k);
        let (lo, hi) = (lo_pos - tile * 0.65, hi_pos + self.area.h + tile * 0.65);
        if !self.cuts.is_empty() {
            let mut from = None;
            let mut to = 0;
            for i in 0..=last {
                let (y, h) = strip_at(&self.cuts, i, self.total, k);
                if from.is_none() && y + h > lo {
                    from = Some(i);
                }
                if y < hi {
                    to = i;
                }
            }
            let from = from.unwrap_or(last);
            return (from, to.max(from));
        }
        let from = ((lo / tile).floor() as i32).clamp(0, last);
        let to = ((hi / tile).floor() as i32).clamp(0, last);
        (from, to)
    }
    /// Update scroll viewport/content bounds IN PLACE across background data refreshes
    /// (`Stats`, `Timer`, `Net`) without destroying `Body`, resetting scroll, or replaying sprites!
    fn resize_in_place(&mut self, cx: &Cx, area: Rect, total: f32) -> Result<()> {
        let k = cx.scale;
        let area_changed = self.area != area;
        self.area = area;
        self.total = total;
        self.last_range = None;
        // Content that shrank: cuts that fell off its end go; the last strip simply grows or shrinks.
        let gap = MIN_CUT_GAP;
        self.cuts.retain(|c| total - *c >= gap);
        if area_changed {
            let a = px(area, k);
            self.clip.SetOffset(Vector3 { X: a.x, Y: a.y, Z: 0.0 })?;
            self.clip.SetSize(Vector2 { X: a.w, Y: a.h })?;
        }
        let prev = self.scroll.target();
        let spring = cx.motion.wheel_scroll();
        let next = self.scroll.preserve_bounds(Instant::now(), self.limit(), spring);
        if (next - prev).abs() > 0.5 {
            play::scroll_to(&self.scroller.cast()?, -(next * k).round(), spring)?;
        }
        for (i, l) in &self.strips {
            let (y, _) = strip_at(&self.cuts, *i, self.total, k);
            let top = (y * k).round();
            let _ = play::stop_band_cascade(&l.visual.cast()?, top);
            if self.limit() > 0.0 {
                let _ = soft_edges(cx.gfx, l, &self.scroller.cast()?, top, self.area.h * k, self.total * k, 26.0 * k);
            }
        }
        self.mark(k, None)
    }
    fn paint(&mut self, cx: &Cx, w: &What, again: bool) -> Result<()> {
        let k = cx.scale;
        if !self.probed {
            self.probed = true;
            if !self.entered && self.cascade && !cx.motion.reduced && self.total > 2.0 * MIN_CUT_GAP && self.total <= MAX_CUT_TOTAL {
                self.probe_cuts(cx, w)?;
            }
        }
        let (from, to) = self.strip_range(k);
        // On periodic data ticks (`again == true`), repaint ONLY strictly visible strips and drop
        // stale off-screen strips so live updates never waste CPU/RAM on rows you cannot see!
        let (paint_from, paint_to, keep_lo, keep_hi) = if again {
            let tile = tile(k);
            let cur = self.scroll.value(Instant::now());
            let tgt = self.scroll.target();
            let lo = cur.min(tgt);
            let hi = cur.max(tgt) + self.area.h;
            let last = self.last_strip(k);
            let (vf, vt) = if !self.cuts.is_empty() {
                let mut vf = None;
                let mut vt = 0;
                for i in 0..=last {
                    let (y, h) = strip_at(&self.cuts, i, self.total, k);
                    if vf.is_none() && y + h > lo {
                        vf = Some(i);
                    }
                    if y < hi {
                        vt = i;
                    }
                }
                let vf = vf.unwrap_or(last);
                (vf, vt.max(vf))
            } else {
                let vf = ((lo / tile).floor() as i32).clamp(0, last);
                let vt = ((hi / tile).floor() as i32).clamp(0, last);
                (vf, vt)
            };
            // Always keep 1-strip lookahead (and every strip when `last <= 4`) so periodic ticks
            // never evict adjacent strips mid-scroll.
            let (klo, khi) = if last <= 4 { (0, last) } else { ((vf - 1).max(0), (vt + 1).min(last)) };
            (vf, vt, klo, khi)
        } else {
            (from, to, from - 1, to + 1)
        };
        let kids = self.scroller.Children()?;
        let strip_kids = self.strips_host.Children()?;
        self.strips.retain(|i, l| {
            let keep = (keep_lo..=keep_hi).contains(i);
            if !keep {
                let _ = strip_kids.Remove(&l.visual);
                l.release();
            }
            keep
        });
        self.strip_outs.retain(|i, _| self.strips.contains_key(i));
        for i in paint_from..=paint_to {
            if self.strips.contains_key(&i) && !again {
                continue;
            }
            let (y, h) = strip_at(&self.cuts, i, self.total, k);
            let fresh = !self.strips.contains_key(&i);
            if fresh {
                self.strips.insert(i, cx.gfx.layer()?);
            }
            let l = &self.strips[&i];
            let mut strip_out = Out::default();
            let pal = cx.st.palette_for(w);
            l.paint(self.area.w, h, k, |p| {
                p.inner(rect(0.0, -y, self.area.w, self.total), |p| {
                    let mut ui = Ui::with_palette(p, cx.st, cx.ctx, pal);
                    views::body(&mut ui, w);
                    strip_out = ui.out;
                })
            })?;
            self.strip_outs.insert(i, strip_out);
            if fresh {
                let top = (y * k).round();
                let h_px = (h * k).ceil();
                l.visual.SetOffset(Vector3 { X: 0.0, Y: top, Z: 0.0 })?;
                if self.limit() > 0.0 {
                    soft_edges(cx.gfx, l, &self.scroller.cast()?, top, self.area.h * k, self.total * k, 26.0 * k)?;
                }
                strip_kids.InsertAtTop(&l.visual)?;
                if !self.entered && self.cascade && !cx.motion.reduced {
                    let idx = self.cascade_base + (i - from).max(0) as usize;
                    let _ = play::band_cascade(&l.visual.cast()?, idx, top, self.area.w * k, h_px, k, false);
                }
            }
        }
        self.last_range = Some((paint_from, paint_to));
        self.out = merge_strip_outs(&self.strip_outs);
        match self.out.ring {
            Some((r, q)) => {
                let pal = cx.st.palette_for(w);
                if self.ring.is_none() {
                    let f = Frame::new(cx.gfx, (self.area.w * k, self.total * k), (2.0 * k).round(), pal.accent)?;
                    kids.InsertAtTop(&f.visual)?;
                    self.ring = Some(f);
                }
                let f = self.ring.as_ref().unwrap();
                if cx.st.cfg.bar.venom {
                    f.go_venom(px(r, k), q * k, cx.motion.venom_lead(), cx.motion.venom_trail(), Duration::ZERO)?;
                } else {
                    f.go(px(r, k), q * k, cx.motion.follow(), Duration::ZERO)?;
                }
            }
            None => {
                if let Some(f) = self.ring.take() {
                    kids.Remove(&f.visual)?;
                }
            }
        }
        let pal = cx.st.palette_for(w);
        match (self.out.caret, &self.caret) {
            (Some(r), Some(c)) => c.place(px(r, k))?,
            (Some(r), None) => {
                let c = Caret::new(cx.gfx, pal.accent)?;
                kids.InsertAtTop(&c.visual)?;
                c.place(px(r, k))?;
                self.caret = Some(c);
            }
            (None, _) => {
                if let Some(c) = self.caret.take() {
                    kids.Remove(&c.visual)?;
                }
            }
        }
        let body_size = rect(0.0, 0.0, self.area.w * k, self.total * k);
        let list = std::mem::take(&mut self.out.sprites);
        let allow_enter = !self.entered;
        sync_sprites(
            cx,
            &pal,
            &mut self.sprites,
            &mut self.gone,
            &mut self.dust,
            &self.sprites_under,
            &self.sprites_host,
            &self.sprites_host,
            body_size,
            None,
            &list,
            allow_enter,
        )?;
        self.entered = true;
        self.out.sprites = list;
        Ok(())
    }
    fn tick(&mut self, now: Instant) -> Option<Instant> {
        self.gone.retain(|(host, v, t)| {
            if now >= *t {
                let _ = host.Children().and_then(|c| c.Remove(v));
            }
            now < *t
        });
        self.dust.retain_mut(|(host, d, t)| {
            if now >= *t {
                let _ = host.Children().and_then(|c| c.Remove(&d.visual));
                d.release();
            }
            now < *t
        });
        self.gone.iter().map(|g| g.2).chain(self.dust.iter().map(|d| d.2)).min()
    }
    /// Scroll no further than it takes to see all of `r`.
    fn show(&mut self, cx: &Cx, w: &What, r: Rect) -> Result<()> {
        let spring = cx.motion.scroll();
        let pos = self.scroll_pos();
        // Clear of the edges, where everything fades. At the top the heading above it comes along.
        const EDGE: f32 = 24.0;
        if r.y < 60.0 {
            self.go(cx, w, 0.0, spring)
        } else if r.y - EDGE < pos {
            self.go(cx, w, r.y - EDGE, spring)
        } else if r.bottom() + EDGE > pos + self.area.h {
            self.go(cx, w, r.bottom() + EDGE - self.area.h, spring)
        } else {
            Ok(())
        }
    }
    fn limit(&self) -> f32 {
        (self.total - self.area.h).max(0.0)
    }
    /// Put the mark on the right edge where the scrolling has got to.
    fn mark(&self, k: f32, spring: Option<Spring>) -> Result<()> {
        let h = (self.area.h * self.area.h / self.total.max(1.0)).max(24.0);
        let y = (self.area.h - h) * self.scroll_pos() / self.limit().max(1.0);
        self.thumb.SetSize(Vector2 { X: (3.0 * k).round(), Y: h * k })?;
        glide(&self.thumb, ((self.area.w - 4.0) * k).round(), y * k, spring)
    }
    fn flash_thumb(&mut self, cx: &Cx, now: Instant) -> Result<()> {
        if self.thumb_fade_at.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(220)) {
            return Ok(());
        }
        self.thumb_fade_at = Some(now);
        let a = cx.gfx.compositor.CreateScalarKeyFrameAnimation()?;
        for (t, v) in [(0.1, 1.0), (0.6, 1.0), (1.0, 0.0)] {
            a.InsertKeyFrame(t, v)?;
        }
        a.SetDuration(lumo_compose::glass::span(Duration::from_millis(900)))?;
        self.thumb.StartAnimation(h!("Opacity"), &a)
    }
    fn wheel(&mut self, cx: &Cx, w: &What, delta: f32) -> Result<()> {
        let now = Instant::now();
        let spring = cx.motion.wheel_scroll();
        let prev = self.scroll.target();
        let next = self.scroll.wheel(now, delta, spring);
        if (next - prev).abs() < 0.05 {
            return Ok(());
        }
        let want = self.strip_range(cx.scale);
        if !strips_cover_range(self.last_range, want, |i| self.strips.contains_key(&i)) {
            self.paint(cx, w, false)?;
        }
        play::scroll_to(&self.scroller.cast()?, -(next * cx.scale).round(), spring)?;
        self.mark(cx.scale, spring)?;
        self.flash_thumb(cx, now)
    }
    fn go(&mut self, cx: &Cx, w: &What, to: f32, spring: Option<Spring>) -> Result<()> {
        let now = Instant::now();
        let prev = self.scroll.target();
        let next = self.scroll.go(now, to, spring);
        if (next - prev).abs() < 0.05 {
            return Ok(());
        }
        let want = self.strip_range(cx.scale);
        if !strips_cover_range(self.last_range, want, |i| self.strips.contains_key(&i)) {
            self.paint(cx, w, false)?;
        }
        play::scroll_to(&self.scroller.cast()?, -(next * cx.scale).round(), spring)?;
        // Show for a moment where we are.
        self.mark(cx.scale, spring)?;
        self.flash_thumb(cx, now)
    }
    /// Begin where the page before this one had got to.
    fn resume(&mut self, cx: &Cx, w: &What, at: f32) -> Result<()> {
        let next = self.scroll.go(Instant::now(), at, None);
        self.paint(cx, w, false)?;
        play::scroll_to(&self.scroller.cast()?, -(next * cx.scale).round(), None)?;
        self.mark(cx.scale, None)
    }
}

/// A picture sprite: `holder` glides to its slot, `wave` rides the cursor wave,
/// and `layer` handles press squash, hops and emerge animations.
struct Pic {
    holder: ContainerVisual,
    wave: ContainerVisual,
    layer: Layer,
    _lens: Option<CompositionPropertySet>,
}

/// GPU-composited capsule slider sprite: `bar` runs 60–120Hz fill springs on the GPU while
/// `overlay` paints ONLY the crisp left icon & right numeric readout on top (repainted only when
/// the readout or ink contrast crosses a threshold).
struct SliderLive {
    holder: ContainerVisual,
    bar: SliderBar,
    overlay: Layer,
    overlay_key: (Option<char>, String, bool, bool, Color, Color),
}

/// A sprite on screen.
struct Live {
    sprite: Sprite,
    host: ContainerVisual,
    pic: Option<Pic>,
    dot: Option<Frame>,
    ring: Option<RingGauge>,
    slider: Option<SliderLive>,
    wavy: Option<WavyBar>,
    moon: Option<MoonFill>,
    ai_orbit: Option<AiOrbitRing>,
    ai_dots: Option<AiThinkingDots>,
    tab_pill: Option<TabPill>,
}

/// Start a subtle infinite GPU breathing pulse on a live indicator dot (0% CPU).
fn start_pulse(v: &Visual) -> Result<()> {
    let c = v.Compositor()?;
    let ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.42, Y: 0.0 }, Vector2 { X: 0.58, Y: 1.0 })?;
    let dur = lumo_compose::glass::span(Duration::from_millis(1400));
    for prop in [h!("Scale.X"), h!("Scale.Y")] {
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, 0.92)?;
        a.InsertKeyFrameWithEasingFunction(0.5, 1.18, &ease)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 0.92, &ease)?;
        a.SetDuration(dur)?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        v.StartAnimation(prop, &a)?;
    }
    let op = c.CreateScalarKeyFrameAnimation()?;
    op.InsertKeyFrame(0.0, 0.72)?;
    op.InsertKeyFrameWithEasingFunction(0.5, 1.0, &ease)?;
    op.InsertKeyFrameWithEasingFunction(1.0, 0.72, &ease)?;
    op.SetDuration(dur)?;
    op.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
    v.StartAnimation(h!("Opacity"), &op)
}

#[allow(clippy::too_many_arguments)]
fn sync_sprites(
    cx: &Cx,
    pal: &lumo_core::color::Palette,
    map: &mut HashMap<String, Live>,
    gone: &mut Vec<(ContainerVisual, Visual, Instant)>,
    dust: &mut Vec<(ContainerVisual, DustVanish, Instant)>,
    host_under: &ContainerVisual,
    host_in: &ContainerVisual,
    host_above: &ContainerVisual,
    area: Rect,
    held: Option<&str>,
    list: &[Sprite],
    allow_enter: bool,
) -> Result<()> {
    let k = cx.scale;
    let first = map.is_empty();
    let mut old = std::mem::take(map);
    let ground_of = |d: &Drawn, h: f32| match d {
        Drawn::Mark(_)
        | Drawn::PillDigit { .. }
        | Drawn::ToggleThumb { .. }
        | Drawn::SegmentPill { .. }
        | Drawn::BadgePill { .. }
        | Drawn::PulseDot { .. }
        | Drawn::ToastBadge { .. }
        | Drawn::CheckDot { .. }
        | Drawn::PresetPill { .. }
        | Drawn::Ring { .. }
        | Drawn::EnterCard { .. }
        | Drawn::GroupTile { .. }
        | Drawn::Slider { .. }
        | Drawn::Text { .. }
        | Drawn::Wavy { .. }
        | Drawn::MoonToggle { .. }
        | Drawn::NotifyCard { .. }
        | Drawn::ClipCard { .. }
        | Drawn::SuccessCheck { .. }
        | Drawn::AiOrbit { .. }
        | Drawn::AiDots { .. }
        | Drawn::TabPill { .. } => h / 2.0,
        _ => {
            if cx.st.cfg.bar.edge == Edge::Bottom {
                h
            } else {
                0.0
            }
        }
    };
    for s in list {
        let r = px(s.r, k);
        let was = old.remove(&s.key);
        let fresh = was.is_none();
        let host = if matches!(s.draw, Drawn::TabPill { .. }) {
            host_under
        } else if s.magnify {
            host_above
        } else {
            host_in
        };
        let kids = host.Children()?;
        let mut live = was.unwrap_or_else(|| Live {
            sprite: s.clone(),
            host: host.clone(),
            pic: None,
            dot: None,
            ring: None,
            slider: None,
            wavy: None,
            moon: None,
            ai_orbit: None,
            ai_dots: None,
            tab_pill: None,
        });
        let q = r.h / 2.0;
        match &s.draw {
            Drawn::Dot(col) => {
                if live.dot.is_none() {
                    let f = Frame::new(cx.gfx, (area.w * 4.0, area.h * 2.0), 0.0, *col)?;
                    kids.InsertAtBottom(&f.visual)?;
                    live.dot = Some(f);
                }
                let d = live.dot.as_ref().unwrap();
                if live.sprite.draw != s.draw {
                    d.color(cx.gfx, *col)?;
                }
                if cx.st.cfg.bar.venom {
                    d.go_venom(r, q, cx.motion.venom_lead(), cx.motion.venom_trail(), cx.motion.content_in())?;
                } else {
                    d.go(r, q, cx.motion.follow(), cx.motion.content_in())?;
                }
            }
            Drawn::Ring { col, track, stroke, value, delay_ms } => {
                let stroke_px = (*stroke * k).max(1.5);
                if let Some(rg) = live.ring.as_ref() {
                    let rect_changed = px(live.sprite.r, k) != r;
                    let style_changed = match &live.sprite.draw {
                        Drawn::Ring { col: pc, track: pt, stroke: ps, .. } => *pc != *col || *pt != *track || (*ps - *stroke).abs() > 0.05,
                        _ => true,
                    };
                    if rect_changed {
                        rg.set_rect(r, stroke_px)?;
                    }
                    if style_changed {
                        rg.color(cx.gfx, *col, *track)?;
                    }
                    rg.update(*value, cx.motion.follow(), cx.motion.content_in())?;
                } else {
                    let rg = RingGauge::new(cx.gfx, r, stroke_px, *col, *track)?;
                    kids.InsertAtTop(&rg.visual)?;
                    let delay = Duration::from_millis((*delay_ms as u64).max(s.delay_ms as u64));
                    rg.load(*value, cx.motion.ring_load(), delay)?;
                    live.ring = Some(rg);
                }
            }
            Drawn::Slider { fill_col, track_col, value, glyph, readout, on_fill, on_track } => {
                let v = value.clamp(0.0, 1.0);
                let zero = v <= 0.01;
                let fill_w = if zero { 0.0 } else { (s.r.h + (s.r.w - s.r.h) * v).clamp(s.r.h, s.r.w) };
                let text_on_fill = fill_w >= s.r.w - 42.0;
                let okey = (*glyph, readout.clone(), zero, text_on_fill, *on_fill, *on_track);
                let size_changed = live.sprite.r.w != s.r.w || live.sprite.r.h != s.r.h;
                let local_r = rect(0.0, 0.0, r.w, r.h);
                if let Some(sl) = live.slider.as_mut() {
                    let prev_colors = match &live.sprite.draw {
                        Drawn::Slider { fill_col: pf, track_col: pt, .. } => (*pf, *pt),
                        _ => (*fill_col, *track_col),
                    };
                    if size_changed {
                        sl.holder.SetSize(Vector2 { X: r.w, Y: r.h })?;
                        sl.bar.set_rect(local_r)?;
                    }
                    if prev_colors != (*fill_col, *track_col) {
                        sl.bar.color(cx.gfx, *fill_col, *track_col)?;
                    }
                    sl.bar.set(v, cx.motion.slider_glide())?;
                    glide(&sl.holder, r.x, r.y, cx.motion.follow())?;
                    if size_changed || sl.overlay_key != okey || sl.overlay.stale() {
                        sl.overlay.paint(s.r.w, s.r.h, k, |p| {
                            draw_slider_overlay(p, p.area(), v, *glyph, readout, *on_fill, *on_track);
                        })?;
                        sl.overlay.stretch()?;
                        sl.overlay.visual.SetSize(Vector2 { X: r.w, Y: r.h })?;
                        sl.overlay_key = okey;
                    }
                } else {
                    let holder = cx.gfx.compositor.CreateContainerVisual()?;
                    holder.SetSize(Vector2 { X: r.w, Y: r.h })?;
                    let bar = SliderBar::new(cx.gfx, local_r, v, *fill_col, *track_col)?;
                    let overlay = cx.gfx.layer()?;
                    overlay.paint(s.r.w, s.r.h, k, |p| {
                        draw_slider_overlay(p, p.area(), v, *glyph, readout, *on_fill, *on_track);
                    })?;
                    overlay.stretch()?;
                    overlay.visual.SetSize(Vector2 { X: r.w, Y: r.h })?;
                    holder.Children()?.InsertAtTop(&bar.visual)?;
                    holder.Children()?.InsertAtTop(&overlay.visual)?;
                    kids.InsertAtTop(&holder)?;
                    glide(&holder, r.x, r.y, None)?;
                    live.slider = Some(SliderLive { holder, bar, overlay, overlay_key: okey });
                }
            }
            Drawn::Wavy { value, active_col, track_col, moving } => {
                let v = if *value < 0.0 { -1.0 } else { value.clamp(0.0, 1.0) };
                let active_motion = *moving && !cx.motion.reduced;
                if let Some(wb) = live.wavy.as_ref() {
                    let rect_changed = px(live.sprite.r, k) != r;
                    let cols_changed = match &live.sprite.draw {
                        Drawn::Wavy { active_col: pa, track_col: pt, .. } => *pa != *active_col || *pt != *track_col,
                        _ => true,
                    };
                    if rect_changed {
                        wb.set_rect(r, k)?;
                    }
                    if cols_changed {
                        wb.color(cx.gfx, *active_col, *track_col)?;
                    }
                    wb.set(v, cx.motion.follow())?;
                    wb.set_active(active_motion)?;
                } else {
                    let wb = WavyBar::new(cx.gfx, r, k, v, *active_col, *track_col)?;
                    kids.InsertAtTop(&wb.visual)?;
                    wb.set_active(active_motion)?;
                    live.wavy = Some(wb);
                }
            }
            Drawn::MoonToggle { on, size, dim_col, active_col } => {
                if let Some(m) = live.moon.as_ref() {
                    m.visual.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
                    m.set(*on, *size, k, *dim_col, *active_col, cx.motion)?;
                } else {
                    let m = MoonFill::new(cx.gfx, *size, k, *dim_col, *active_col, *on)?;
                    m.visual.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
                    kids.InsertAtTop(&m.visual)?;
                    live.moon = Some(m);
                }
            }
            Drawn::AiOrbit { accent, active } => {
                let run = *active && !cx.motion.reduced;
                if let Some(o) = live.ai_orbit.as_ref() {
                    let prev_accent = match &live.sprite.draw {
                        Drawn::AiOrbit { accent: pa, .. } => *pa,
                        _ => *accent,
                    };
                    if prev_accent != *accent {
                        o.color(cx.gfx, *accent)?;
                    }
                    o.visual.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
                    o.set_active(run)?;
                } else {
                    let o = AiOrbitRing::new(cx.gfx, r, *accent)?;
                    kids.InsertAtTop(&o.visual)?;
                    o.set_active(run)?;
                    live.ai_orbit = Some(o);
                }
            }
            Drawn::AiDots { color, active } => {
                let run = *active && !cx.motion.reduced;
                if let Some(d) = live.ai_dots.as_ref() {
                    let prev_color = match &live.sprite.draw {
                        Drawn::AiDots { color: pc, .. } => *pc,
                        _ => *color,
                    };
                    if prev_color != *color {
                        d.color(cx.gfx, *color)?;
                    }
                    d.visual.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
                    d.set_active(run)?;
                } else {
                    let d = AiThinkingDots::new(cx.gfx, r, *color)?;
                    kids.InsertAtTop(&d.visual)?;
                    d.set_active(run)?;
                    live.ai_dots = Some(d);
                }
            }
            Drawn::TabPill { rad, color, .. } => {
                if live.tab_pill.is_none() {
                    let tp = TabPill::new(cx.gfx)?;
                    kids.InsertAtTop(tp.visual())?;
                    live.tab_pill = Some(tp);
                }
                if let Some(tp) = live.tab_pill.as_mut() {
                    tp.move_to(cx.gfx, r, *rad * k, *color, cx.motion);
                }
            }
            _ => {
                let changed = live.sprite.draw != s.draw || live.sprite.r.w != s.r.w || live.sprite.r.h != s.r.h;
                let size_changed = live.sprite.r.w != s.r.w || live.sprite.r.h != s.r.h;
                let moved = (live.sprite.r.x - s.r.x).abs() > 0.5 || (live.sprite.r.y - s.r.y).abs() > 0.5;
                if live.pic.is_none() {
                    let c = &cx.gfx.compositor;
                    let (holder, wave, layer) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?, cx.gfx.layer()?);
                    wave.Children()?.InsertAtTop(&layer.visual)?;
                    holder.Children()?.InsertAtTop(&wave)?;
                    kids.InsertAtTop(&holder)?;
                    live.pic = Some(Pic { holder, wave, layer, _lens: None });
                }
                let pic = live.pic.as_mut().unwrap();
                if fresh || changed || pic.layer.stale() {
                    let more = if s.magnify { 2.0 } else { 1.0 };
                    pic.layer.paint(s.r.w, s.r.h, k * more, |p| {
                        let a = p.area();
                        draw_sprite(p, pal, &s.draw, a)
                    })?;
                    pic.layer.stretch()?;
                    pic.layer.visual.SetSize(Vector2 { X: r.w, Y: r.h })?;
                    pic.wave.SetSize(Vector2 { X: r.w, Y: r.h })?;
                    pic.holder.SetSize(Vector2 { X: r.w, Y: r.h })?;
                }
                if fresh || size_changed {
                    let ground = ground_of(&s.draw, r.h);
                    pic.layer.visual.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: ground, Z: 0.0 })?;
                    if s.magnify {
                        let g = if cx.st.cfg.bar.edge == Edge::Bottom { r.h } else { 0.0 };
                        pic.wave.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: g, Z: 0.0 })?;
                        pic.holder.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: g, Z: 0.0 })?;
                        if !cx.motion.reduced {
                            pic._lens = Some(cx.lens.attach(&pic.holder.cast()?, &pic.wave.cast()?, r.w / 2.0)?);
                        }
                    }
                    if matches!(s.draw, Drawn::PulseDot { .. }) && !cx.motion.reduced {
                        start_pulse(&pic.layer.visual.cast()?)?;
                    }
                }
                if held != Some(s.key.as_str()) {
                    let move_spring = if fresh || matches!(s.draw, Drawn::PresetPill { .. }) {
                        None
                    } else if matches!(s.draw, Drawn::ToggleThumb { .. }) {
                        cx.motion.bounce()
                    } else if matches!(s.draw, Drawn::SegmentPill { .. }) {
                        cx.motion.tab_slide()
                    } else {
                        cx.motion.follow()
                    };
                    glide(&pic.holder, r.x, r.y, move_spring)?;
                }
                let delay = Duration::from_millis(s.delay_ms as u64);
                let pop_always = matches!(
                    s.draw,
                    Drawn::PillDigit { .. }
                        | Drawn::ToastBadge { .. }
                        | Drawn::BadgePill { .. }
                        | Drawn::PresetPill { .. }
                        | Drawn::EnterCard { .. }
                        | Drawn::GroupTile { .. }
                        | Drawn::SuccessCheck { .. }
                );
                if fresh && (!first || pop_always) {
                    match &s.draw {
                        Drawn::EnterCard { entrance, .. } if allow_enter && entrance.is_active() => {
                            let v: Visual = pic.layer.visual.cast()?;
                            let sp = if entrance.rise_px <= 12.5 { cx.motion.text_enter() } else { cx.motion.card_enter() };
                            let boosted = Entrance::new(
                                entrance.stagger_ms.saturating_add(32),
                                entrance.rise_px.max(14.0),
                                entrance.from_scale.min(0.93),
                            );
                            enter_visual(&v, boosted, k, sp, cx.motion.content_in())?;
                        }
                        Drawn::EnterCard { .. } => {}
                        Drawn::GroupTile { drop_target, pop_seq, entrance, .. } => {
                            let v: Visual = pic.layer.visual.cast()?;
                            if *pop_seq > 0 {
                                play::group_merge_pop(&v, cx.motion.group_pop())?;
                            } else if allow_enter && entrance.is_active() {
                                enter_visual(&v, *entrance, k, cx.motion.card_enter(), cx.motion.content_in())?;
                            }
                            if *drop_target {
                                play::group_target_bloom(&v, true, cx.motion.group_target())?;
                            }
                        }
                        Drawn::PresetPill { .. } => {
                            let v: Visual = pic.layer.visual.cast()?;
                            let idx = (s.delay_ms / 22) as usize;
                            play::preset_pop_in(&v, idx, cx.motion.panel(), cx.motion.content_in())?;
                        }
                        Drawn::CheckDot { .. } => {
                            let v: Visual = pic.layer.visual.cast()?;
                            play::row_enter(&v, -8.0 * k, cx.motion.follow(), cx.motion.content_in(), delay)?;
                        }
                        Drawn::NotifyCard { stack_order: Some(idx), .. } => {
                            let v: Visual = pic.layer.visual.cast()?;
                            let from_dy = -((*idx + 1) as f32 * 22.0).min(88.0) * k;
                            play::stack_deploy(&v, from_dy, *idx, cx.motion.stack_deploy(), cx.motion.content_in())?;
                        }
                        Drawn::NotifyCard { stack_order: None, .. } | Drawn::ClipCard { .. } => {
                            let v: Visual = pic.layer.visual.cast()?;
                            play::row_enter(&v, 10.0 * k, cx.motion.card_enter(), cx.motion.content_in(), delay)?;
                        }
                        Drawn::SuccessCheck { .. } => {
                            let v: Visual = pic.layer.visual.cast()?;
                            play::success_check_pop(&v, cx.motion.bounce())?;
                        }
                        _ => {
                            fade(&pic.holder, Some(0.0), 1.0, cx.motion.content_in(), delay)?;
                            let from_scale = match s.draw {
                                Drawn::PillDigit { .. } => 0.50,
                                Drawn::ToastBadge { .. } => 0.42,
                                Drawn::BadgePill { .. } => 0.35,
                                _ => 0.40,
                            };
                            scale(&pic.layer.visual, Some(from_scale), 1.0, cx.motion.bounce(), delay)?;
                        }
                    }
                } else if !fresh && !cx.motion.reduced {
                    match &s.draw {
                        Drawn::GroupTile { drop_target, pop_seq, .. } => {
                            let (prev_target, prev_pop) = match &live.sprite.draw {
                                Drawn::GroupTile { drop_target: pd, pop_seq: pp, .. } => (*pd, *pp),
                                _ => (false, 0),
                            };
                            let v: Visual = pic.layer.visual.cast()?;
                            if *pop_seq > 0 && *pop_seq != prev_pop {
                                play::group_merge_pop(&v, cx.motion.group_pop())?;
                            }
                            if prev_target != *drop_target {
                                play::group_target_bloom(&v, *drop_target, cx.motion.group_target())?;
                            }
                        }
                        Drawn::PillDigit { .. } if changed => {
                            scale(&pic.layer.visual, Some(0.82), 1.0, cx.motion.bounce(), delay)?;
                        }
                        Drawn::ToggleThumb { .. } if moved => {
                            scale(&pic.layer.visual, Some(0.80), 1.0, cx.motion.bounce(), Duration::ZERO)?;
                        }
                        Drawn::SegmentPill { .. } if moved || changed => {
                            scale(&pic.layer.visual, Some(0.92), 1.0, cx.motion.follow(), Duration::ZERO)?;
                        }
                        Drawn::BadgePill { .. } if changed => {
                            scale(&pic.layer.visual, Some(0.72), 1.0, cx.motion.bounce(), Duration::ZERO)?;
                        }
                        Drawn::CheckDot { .. } if changed => {
                            let v: Visual = pic.layer.visual.cast()?;
                            play::row_pulse(&v, cx.motion.bounce())?;
                        }
                        Drawn::PresetPill { .. } if changed => {
                            let v: Visual = pic.layer.visual.cast()?;
                            play::row_pulse(&v, cx.motion.follow())?;
                        }
                        _ => {}
                    }
                }
            }
        }
        live.sprite = s.clone();
        map.insert(s.key.clone(), live);
    }
    let out = cx.motion.popover();
    let mut expanded_groups: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut collapsed_stacks: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for live in map.values() {
        if let Drawn::NotifyCard { group_key, count, stack_order, .. } = &live.sprite.draw {
            if stack_order.is_some() {
                expanded_groups.insert(group_key.as_str());
            } else if *count > 1 {
                collapsed_stacks.insert(group_key.as_str());
            }
        }
    }
    let mut notify_dust_items: Vec<(u16, Live)> = Vec::new();
    let mut vanish_items: Vec<(u16, Live)> = Vec::new();
    let mut collapse_items: Vec<(usize, Live)> = Vec::new();
    for (_, l) in old {
        match &l.sprite.draw {
            Drawn::NotifyCard { group_key, vanish_order, stack_order, .. } => {
                match classify_notify_card_exit(group_key, *stack_order, &expanded_groups, &collapsed_stacks) {
                    NotifyExit::ExpandFade => {
                        // Expanding a collapsed stack: fade the old stack cover swiftly with zero pixel dust
                        // so the child cards cascade out cleanly via `play::stack_deploy`.
                        if let Some(pic) = &l.pic {
                            let quick = Duration::from_millis(65);
                            let v: Visual = pic.holder.cast()?;
                            fade(&v, None, 0.0, quick, Duration::ZERO)?;
                            gone.push((l.host, v, Instant::now() + quick));
                        }
                    }
                    NotifyExit::Collapse(idx) => {
                        collapse_items.push((idx, l));
                    }
                    NotifyExit::Vanish => {
                        notify_dust_items.push((*vanish_order, l));
                    }
                }
                continue;
            }
            Drawn::ClipCard { vanish_order, .. } => {
                vanish_items.push((*vanish_order, l));
                continue;
            }
            _ => {}
        }
        if let Some(mut tp) = l.tab_pill {
            tp.hide();
            let v: Visual = tp.visual().cast()?;
            fade(&v, None, 0.0, out, Duration::ZERO)?;
            gone.push((l.host, v, Instant::now() + out));
            continue;
        }
        let v: Visual = match (&l.pic, &l.dot, &l.ring, &l.slider, &l.wavy, &l.moon, &l.ai_orbit, &l.ai_dots) {
            (Some(pic), _, _, _, _, _, _, _) => {
                match l.sprite.draw {
                    Drawn::CheckDot { .. } | Drawn::PresetPill { .. } => {
                        let lv: Visual = pic.layer.visual.cast()?;
                        play::row_exit(&lv, -6.0 * k, cx.motion.retreat(), out)?;
                        gone.push((l.host, pic.holder.cast()?, Instant::now() + out));
                        continue;
                    }
                    _ => {
                        zoom(&pic.layer.visual, None, 0.4, out)?;
                        pic.holder.cast()?
                    }
                }
            }
            (_, Some(d), _, _, _, _, _, _) => d.visual.cast()?,
            (_, _, Some(rg), _, _, _, _, _) => rg.visual.cast()?,
            (_, _, _, Some(sl), _, _, _, _) => {
                sl.overlay.release();
                sl.holder.cast()?
            }
            (_, _, _, _, Some(wb), _, _, _) => {
                let _ = wb.set_active(false);
                wb.visual.cast()?
            }
            (_, _, _, _, _, Some(m), _, _) => {
                m.release();
                m.visual.cast()?
            }
            (_, _, _, _, _, _, Some(o), _) => {
                let _ = o.set_active(false);
                o.visual.cast()?
            }
            (_, _, _, _, _, _, _, Some(d)) => {
                let _ = d.set_active(false);
                d.visual.cast()?
            }
            _ => continue,
        };
        fade(&v, None, 0.0, out, Duration::ZERO)?;
        gone.push((l.host, v, Instant::now() + out));
    }
    // Zero-CPU GPU Thanos pixel-dust disintegration for dismissed / cleared notification cards.
    notify_dust_items.sort_by_key(|(ord, _)| *ord);
    let dust_count = notify_dust_items.len();
    let dust_density = if dust_count <= 2 { 48 } else if dust_count <= 5 { 28 } else { 0 };
    for (idx, (_, l)) in notify_dust_items.into_iter().enumerate() {
        if let Some(pic) = l.pic {
            let delay_ms = if dust_count > 1 { (idx as u64).min(6) * 55 } else { 0 };
            if idx < 6 && dust_density > 0 && !cx.motion.reduced {
                let _ = l.host.Children().and_then(|c| c.Remove(&pic.holder));
                let _ = pic.wave.Children().and_then(|c| c.Remove(&pic.layer.visual));
                let rect_px = px(l.sprite.r, k);
                if let Ok((dv, total_dur)) = play::thanos_vanish(cx.gfx, pic.layer, rect_px, k, delay_ms, dust_density, cx.motion) {
                    let _ = l.host.Children().and_then(|c| c.InsertAtTop(&dv.visual));
                    dust.push((l.host, dv, Instant::now() + total_dur + Duration::from_millis(30)));
                }
            } else {
                let lv: Visual = pic.layer.visual.cast()?;
                let total_dur = play::card_vanish_scaled(&lv, delay_ms, k, cx.motion)?;
                gone.push((l.host, pic.holder.cast()?, Instant::now() + total_dur + Duration::from_millis(20)));
            }
        }
    }
    vanish_items.sort_by_key(|(ord, _)| *ord);
    let stagger = vanish_items.len() > 1;
    for (idx, (_, l)) in vanish_items.into_iter().enumerate() {
        if let Some(pic) = l.pic {
            let lv: Visual = pic.layer.visual.cast()?;
            let delay_ms = if stagger { (idx as u64).min(8) * 22 } else { 0 };
            let total_dur = play::card_vanish_scaled(&lv, delay_ms, k, cx.motion)?;
            gone.push((l.host, pic.holder.cast()?, Instant::now() + total_dur + Duration::from_millis(20)));
        }
    }
    collapse_items.sort_by_key(|(idx, _)| *idx);
    for (idx, l) in collapse_items {
        if let Some(pic) = l.pic {
            let lv: Visual = pic.layer.visual.cast()?;
            let to_dy = -((idx + 1) as f32 * 20.0).min(80.0) * k;
            let total_dur = play::stack_collapse(&lv, to_dy, idx, cx.motion)?;
            gone.push((l.host, pic.holder.cast()?, Instant::now() + total_dur + Duration::from_millis(20)));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotifyExit {
    ExpandFade,
    Collapse(usize),
    Vanish,
}

fn classify_notify_card_exit(
    group_key: &str,
    stack_order: Option<usize>,
    expanded_groups: &std::collections::HashSet<&str>,
    collapsed_stacks: &std::collections::HashSet<&str>,
) -> NotifyExit {
    match stack_order {
        None if expanded_groups.contains(group_key) => NotifyExit::ExpandFade,
        Some(idx) if collapsed_stacks.contains(group_key) => NotifyExit::Collapse(idx),
        _ => NotifyExit::Vanish,
    }
}

/// What can happen to a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Poke {
    Down,
    Up,
    /// So many units high.
    Hop(f32),
    Dip,
}
/// How far a hop goes when something opens, and when it only comes to the front.
pub const LEAP: f32 = 15.0;
pub const STEP: f32 = 6.0;

impl Drop for Body {
    fn drop(&mut self) {
        for (_, d, _) in &mut self.dust {
            d.release();
        }
        for l in self.strips.values() {
            l.release();
        }
        for s in self.sprites.values() {
            if let Some(pic) = &s.pic {
                pic.layer.release();
            }
            if let Some(sl) = &s.slider {
                sl.overlay.release();
            }
            if let Some(wb) = &s.wavy {
                wb.release();
            }
            if let Some(m) = &s.moon {
                m.release();
            }
        }
    }
}

/// One content of the glass. Another panel is a new page fading in; another list under the
/// same chrome keeps this page and cross-fades only the list.
/// `pin_root` and `pin_above` stay pinned to the glass shape via expression animations so
/// local transition animations (slide/scale) on `root` and `above` never overwrite `glass.pin()`.
pub struct Page {
    pin_root: ContainerVisual,
    pin_above: ContainerVisual,
    root: ContainerVisual,
    above: ContainerVisual,
    /// Dedicated underlay container strictly BELOW `chrome_host` so GPU `TabPill` glides under crisp D2D text.
    sprites_under: ContainerVisual,
    sprites_in: ContainerVisual,
    /// Container holding horizontal GPU chrome bands (`1` band for bar pills/tips/resized views, `~84 DIP` bands on fresh open).
    chrome_host: ContainerVisual,
    chrome_bands: Vec<(Layer, f32, f32)>,
    bands_entered: bool,
    /// Card-gap cuts (physical pixels) the chrome was split along on open; empty = one band.
    band_cuts: Vec<f32>,
    /// The open-bounce of the chrome bands ran, so the page root must not bounce a second time.
    cascaded: bool,
    /// Physical height (`p.h`) at which `chrome_bands` were initially cascaded; resizing collapses to 1 seamless layer.
    bands_height: f32,
    size: Rect,
    body: Option<Body>,
    hover: Option<Frame>,
    ring: Option<Frame>,
    focus: Option<Frame>,
    caret: Option<Caret>,
    wave: Option<(Rect, Color, Wave)>,
    countdown: Option<(u64, Rect, bool, Countdown)>,
    marquee: Option<(Rect, String, Marquee)>,
    sprites: HashMap<String, Live>,
    /// On their way out: from where to take them, and when.
    gone: Vec<(ContainerVisual, Visual, Instant)>,
    /// Active GPU Thanos pixel-dust animations released deterministically on completion.
    dust: Vec<(ContainerVisual, DustVanish, Instant)>,
    /// Outgoing `Body` decks kept alive until their crossfade/horizontal swipe completes, then released cleanly.
    old_bodies: Vec<(Body, Instant)>,
    /// Last hovered spot rectangle in page physical pixels so hover glides seamlessly across Chrome <-> Body.
    last_hover_page_rect: Option<(Rect, Instant)>,
    turned: bool,
    /// Becomes `true` after the first sprite sync so 1s ticks/typing NEVER replay open entrance bounces.
    entered: bool,
    /// Follows the pointer, so it is not told where to be.
    pub held: Option<String>,
    pub out: Out,
}

impl Drop for Page {
    fn drop(&mut self) {
        for (_, d, _) in &mut self.dust {
            d.release();
        }
        for (band, _, _) in &self.chrome_bands {
            band.release();
        }
        self.old_bodies.clear();
        for s in self.sprites.values() {
            if let Some(pic) = &s.pic {
                pic.layer.release();
            }
            if let Some(sl) = &s.slider {
                sl.overlay.release();
            }
            if let Some(wb) = &s.wavy {
                wb.release();
            }
            if let Some(m) = &s.moon {
                m.release();
            }
        }
    }
}

impl Page {
    fn new(cx: &Cx, glass: &Glass) -> Result<Page> {
        let c = &cx.gfx.compositor;
        let (pin_root, pin_above) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        let (root, above, sprites_under, chrome_host, sprites_in) = (
            c.CreateContainerVisual()?,
            c.CreateContainerVisual()?,
            c.CreateContainerVisual()?,
            c.CreateContainerVisual()?,
            c.CreateContainerVisual()?,
        );
        root.Children()?.InsertAtTop(&sprites_under)?;
        root.Children()?.InsertAtTop(&chrome_host)?;
        root.Children()?.InsertAtTop(&sprites_in)?;
        pin_root.Children()?.InsertAtTop(&root)?;
        pin_above.Children()?.InsertAtTop(&above)?;
        glass.content.Children()?.InsertAtTop(&pin_root)?;
        glass.above.Children()?.InsertAtTop(&pin_above)?;
        Ok(Page {
            pin_root,
            pin_above,
            root,
            above,
            sprites_under,
            sprites_in,
            chrome_host,
            chrome_bands: vec![],
            bands_entered: false,
            band_cuts: vec![],
            cascaded: false,
            bands_height: 0.0,
            size: Rect::default(),
            body: None,
            hover: None,
            ring: None,
            focus: None,
            caret: None,
            wave: None,
            countdown: None,
            marquee: None,
            sprites: HashMap::new(),
            gone: vec![],
            dust: vec![],
            old_bodies: vec![],
            last_hover_page_rect: None,
            turned: false,
            entered: false,
            held: None,
            out: Out::default(),
        })
    }

    fn pin_size(&mut self, glass: &Glass, p: Rect) -> Result<()> {
        self.size = p;
        glass.pin(&self.pin_root, p.w, p.h)?;
        glass.pin(&self.pin_above, p.w, p.h)?;
        self.root.SetSize(Vector2 { X: p.w, Y: p.h })?;
        self.above.SetSize(Vector2 { X: p.w, Y: p.h })
    }

    fn drop_part(&self, v: &impl Interface) {
        if let Ok(v) = v.cast::<Visual>() {
            let _ = self.root.Children().and_then(|c| c.Remove(&v));
        }
    }

    /// The list that was there fades out under the new one, keeping its strips alive until faded out.
    fn retire(&mut self, cx: &Cx, old: Body) -> Result<()> {
        let out = cx.motion.content_out();
        fade(&old.clip, None, 0.0, out, Duration::ZERO)?;
        self.old_bodies.push((old, Instant::now() + out));
        Ok(())
    }

    /// `at`: the glass' target in units of the interface. `swap`: another list under the same
    /// chrome, so the list cross-fades or horizontally swipes inside its clipped deck and starts at its top.
    fn paint(&mut self, cx: &Cx, glass: &Glass, w: &What, at: Rect, swap: bool) -> Result<()> {
        let k = cx.scale;
        let p = px(at, k);
        if (p.w, p.h) != (self.size.w, self.size.h) {
            self.pin_size(glass, p)?;
            // These are as large as the page.
            for f in [self.hover.take(), self.ring.take(), self.focus.take()].into_iter().flatten() {
                self.drop_part(&f.visual);
            }
            self.last_hover_page_rect = None;
        }
        let mut out = Out::default();
        let pal = cx.st.palette_for(w);
        let resized_after_enter = self.bands_entered && (self.bands_height - p.h).abs() > 0.5;
        // On fresh open / page switch, cut panels & menus along the empty card gaps their view declared
        // (`Ui::section_break`) so every card bounces in whole; with no gaps declared the glass is ONE band
        // that still bounces. Never cut at arbitrary heights: that tears cards in half mid-bounce. On any
        // later dynamic resize (e.g. typing in Start search) collapse to 1 unified chrome layer and stop all
        // band animations so controls can NEVER shear, squash, or seam across a shifted band boundary!
        let eligible = !matches!(w, What::Island(_) | What::Tip(_) | What::Carried(_)) && at.h > 100.0 && !resized_after_enter;
        let fresh_cascade = !self.bands_entered && eligible && !cx.motion.reduced;
        if resized_after_enter {
            self.band_cuts.clear();
            self.cascaded = false;
        } else if fresh_cascade && views::has_chrome_breaks(w) {
            let mut breaks = Vec::new();
            let scrap = cx.gfx.layer()?;
            let drawn = scrap.paint(1.0, 1.0, 1.0, |painter| {
                painter.inner(rect(0.0, 0.0, at.w, at.h), |painter| {
                    let mut ui = Ui::with_palette(painter, cx.st, cx.ctx, pal);
                    views::draw(&mut ui, w);
                    breaks = ui.out.breaks;
                })
            });
            scrap.release();
            drawn?;
            self.band_cuts = snap_cuts(&breaks, p.h, k);
            self.cascaded = true;
        } else if fresh_cascade {
            self.band_cuts.clear();
            self.cascaded = true;
        }
        let band_count = self.band_cuts.len() + 1;
        let band_kids = self.chrome_host.Children()?;
        while self.chrome_bands.len() > band_count {
            if let Some((old, _, _)) = self.chrome_bands.pop() {
                let _ = band_kids.Remove(&old.visual);
                old.release();
            }
        }
        for i in 0..band_count {
            let y0_px = if i == 0 { 0.0 } else { self.band_cuts[i - 1] };
            let y1_px = self.band_cuts.get(i).copied().unwrap_or(p.h);
            let h_px = (y1_px - y0_px).max(1.0);
            let y_dip = y0_px / k;
            let h_dip = (h_px - 0.01).max(1.0) / k;
            if i == self.chrome_bands.len() {
                let l = cx.gfx.layer()?;
                l.visual.SetOffset(Vector3 { X: 0.0, Y: y0_px, Z: 0.0 })?;
                band_kids.InsertAtTop(&l.visual)?;
                self.chrome_bands.push((l, y0_px, h_px));
            }
            let (ref layer, ref mut cur_y, ref mut cur_h) = self.chrome_bands[i];
            let moved = (*cur_y - y0_px).abs() > 0.5 || (*cur_h - h_px).abs() > 0.5;
            *cur_y = y0_px;
            *cur_h = h_px;
            layer.paint(at.w, h_dip, k, |painter| {
                painter.inner(rect(0.0, -y_dip, at.w, at.h), |painter| {
                    let mut ui = Ui::with_palette(painter, cx.st, cx.ctx, pal);
                    views::draw(&mut ui, w);
                    if i == 0 {
                        out = ui.out;
                    }
                })
            })?;
            if fresh_cascade {
                let _ = play::band_cascade(&layer.visual.cast()?, i, y0_px, p.w, h_px, k, false);
            } else if moved || resized_after_enter {
                let _ = play::stop_band_cascade(&layer.visual.cast()?, y0_px);
            }
        }
        self.bands_entered = true;
        self.bands_height = p.h;
        self.out = out;
        self.parts(cx, &pal)?;
        self.sprites(cx, &pal)?;
        match self.out.body {
            Some((area, total)) => {
                if swap || self.body.is_none() {
                    let was = self.body.take();
                    let mut b = Body::new(cx, &self.root, area, total)?;
                    // Start body band cascade cleanly right after chrome header band (`index 1`) so
                    // scrolling lists cascade in lockstep from top to bottom!
                    b.cascade_base = if area.y > 40.0 { 1 } else { 0 };
                    if swap {
                        if cx.st.page_swipe_dir != 0 {
                            let dir = cx.st.page_swipe_dir;
                            let width_px = (area.w * k).max(40.0);
                            let sp = cx.motion.page_swipe();
                            let out_dur = cx.motion.content_in().max(Duration::from_millis(140));
                            b.scroller.SetCenterPoint(Vector3 { X: (area.w * k) * 0.5, Y: (area.h * k) * 0.5, Z: 0.0 })?;
                            // Suppress competing vertical enter bounce while sliding horizontally across deck pages.
                            b.entered = true;
                            b.cascade = false;
                            if let Some(old) = was {
                                play::swipe_deck_transition(&old.scroller.cast()?, &b.scroller.cast()?, dir, width_px, sp, out_dur)?;
                                self.old_bodies.push((old, Instant::now() + out_dur));
                            } else {
                                play::page_swipe_in(&b.scroller.cast()?, dir, width_px, sp)?;
                            }
                        } else {
                            fade(&b.clip, Some(0.0), 1.0, cx.motion.content_in(), Duration::ZERO)?;
                            if let Some(old) = was {
                                self.retire(cx, old)?;
                            }
                        }
                    } else if let Some(old) = was {
                        self.drop_part(&old.clip);
                        let pos = b.scroll.go(Instant::now(), old.scroll_pos(), None);
                        glide(&b.scroller, 0.0, -(pos * k).round(), None)?;
                        b.cascade = false;
                    }
                    // It must be in its place before it is seen for the first time.
                    b.mark(k, None)?;
                    self.body = Some(b);
                } else if let Some(b) = self.body.as_mut() {
                    if b.area != area || (b.total - total).abs() > 0.5 {
                        b.resize_in_place(cx, area, total)?;
                    }
                }
                let b = self.body.as_mut().unwrap();
                b.paint(cx, w, true)?;
                if let Some(auto_y) = self.out.auto_scroll_y.or(b.out.auto_scroll_y) {
                    let target = auto_y.clamp(0.0, b.limit());
                    if (b.scroll_pos() - target).abs() > 1.5 {
                        let sp = if swap { None } else { cx.motion.scroll() };
                        b.go(cx, w, target, sp)?;
                    }
                }
            }
            None => {
                if let Some(b) = self.body.take() {
                    if swap {
                        self.retire(cx, b)?;
                    } else {
                        self.drop_part(&b.clip);
                    }
                }
            }
        }
        if swap {
            // Places have new numbers: no frame may stay on the place it had.
            self.last_hover_page_rect = None;
            if let Some(f) = &self.hover {
                f.reset();
            }
            if let Some(b) = &self.body {
                b.hover.reset();
            }
            self.hover(cx, None)?;
            self.focus(cx, w, None)?;
        }
        Ok(())
    }

    fn parts(&mut self, cx: &Cx, pal: &lumo_core::color::Palette) -> Result<()> {
        let (k, kids) = (cx.scale, self.root.Children()?);
        let area = (self.size.w, self.size.h);
        match self.out.ring {
            Some((r, q)) => {
                if self.ring.is_none() {
                    let f = Frame::new(cx.gfx, area, (2.0 * k).round(), pal.accent)?;
                    kids.InsertAtTop(&f.visual)?;
                    self.ring = Some(f);
                }
                let f = self.ring.as_ref().unwrap();
                if cx.st.cfg.bar.venom {
                    f.go_venom(px(r, k), q * k, cx.motion.venom_lead(), cx.motion.venom_trail(), Duration::ZERO)?;
                } else {
                    f.go(px(r, k), q * k, cx.motion.follow(), Duration::ZERO)?;
                }
            }
            None => {
                if let Some(f) = self.ring.take() {
                    self.drop_part(&f.visual);
                }
            }
        }
        match self.out.wave {
            Some((r, c)) => {
                let r = px(r, k);
                match &mut self.wave {
                    Some((at, col, w)) if *at == r => {
                        if *col != c {
                            *col = c;
                            w.color(cx.gfx, c)?;
                        }
                    }
                    _ => {
                        if let Some(w) = self.wave.take() {
                            self.drop_part(&w.2.visual);
                        }
                        let w = Wave::new(cx.gfx, r, c)?;
                        kids.InsertAtTop(&w.visual)?;
                        self.wave = Some((r, c, w));
                    }
                }
            }
            None => {
                if let Some(w) = self.wave.take() {
                    self.drop_part(&w.2.visual);
                }
            }
        }
        match self.out.countdown {
            Some((id, r, frac, dur, paused, col, track)) => {
                let r = px(r, k);
                match &mut self.countdown {
                    Some((cur_id, at, was_paused, cd)) if *cur_id == id && *at == r => {
                        cd.color(cx.gfx, col, track)?;
                        if *was_paused != paused {
                            *was_paused = paused;
                            if paused || cx.motion.reduced {
                                cd.hold(frac)?;
                            } else {
                                cd.run(frac, dur)?;
                            }
                        }
                    }
                    _ => {
                        if let Some(cd) = self.countdown.take() {
                            self.drop_part(&cd.3.visual);
                        }
                        let cd = Countdown::new(cx.gfx, r, (2.0 * k).max(1.5), col, track)?;
                        if paused || cx.motion.reduced {
                            cd.hold(frac)?;
                        } else {
                            cd.run(frac, dur)?;
                        }
                        kids.InsertAtTop(&cd.visual)?;
                        self.countdown = Some((id, r, paused, cd));
                    }
                }
            }
            None => {
                if let Some(cd) = self.countdown.take() {
                    self.drop_part(&cd.3.visual);
                }
            }
        }
        match self.out.marquee.clone() {
            Some((r, t, s)) => {
                let r = px(r, k);
                if self.marquee.as_ref().is_none_or(|m| m.0 != r || m.1 != t) {
                    if let Some(m) = self.marquee.take() {
                        self.drop_part(&m.2.visual);
                    }
                    let m = Marquee::new(cx.gfx, r, k, &t, s)?;
                    kids.InsertAtTop(&m.visual)?;
                    self.marquee = Some((r, t, m));
                }
            }
            None => {
                if let Some(m) = self.marquee.take() {
                    self.drop_part(&m.2.visual);
                }
            }
        }
        match self.out.caret {
            Some(r) => {
                if self.caret.is_none() {
                    let c = Caret::new(cx.gfx, pal.accent)?;
                    kids.InsertAtTop(&c.visual)?;
                    self.caret = Some(c);
                }
                self.caret.as_ref().unwrap().place(px(r, k))?;
            }
            None => {
                if let Some(c) = self.caret.take() {
                    self.drop_part(&c.visual);
                }
            }
        }
        Ok(())
    }

    /// Match the sprites on screen with the ones the view declared: move, change, add, remove.
    fn sprites(&mut self, cx: &Cx, pal: &lumo_core::color::Palette) -> Result<()> {
        let list = std::mem::take(&mut self.out.sprites);
        let allow_enter = !self.entered;
        sync_sprites(
            cx,
            pal,
            &mut self.sprites,
            &mut self.gone,
            &mut self.dust,
            &self.sprites_under,
            &self.sprites_in,
            &self.above,
            self.size,
            self.held.as_deref(),
            &list,
            allow_enter,
        )?;
        self.entered = true;
        self.out.sprites = list;
        Ok(())
    }
    /// Put a held sprite under the pointer.
    pub fn carry(&self, key: &str, x: f32, k: f32) -> Result<()> {
        if let Some((pic, s)) = self.sprites.get(key).and_then(|l| Some((l.pic.as_ref()?, &l.sprite))) {
            glide(&pic.holder, ((x - s.r.w / 2.0) * k).round(), (s.r.y * k).round(), None)?;
        }
        Ok(())
    }

    /// Let a picture feel what happened to it.
    pub fn poke(&self, cx: &Cx, key: &str, p: Poke) -> Result<()> {
        let Some(pic) = self.sprites.get(key).and_then(|l| l.pic.as_ref()) else { return Ok(()) };
        let bottom = cx.st.cfg.bar.edge == Edge::Bottom;
        let up = if bottom { cx.scale } else { -cx.scale };
        let v: Visual = pic.layer.visual.cast()?;
        match p {
            _ if cx.motion.reduced => Ok(()),
            Poke::Down if cx.st.cfg.bar.venom => {
                go(&v, h!("Scale.X"), None, 1.10, cx.motion.feedback(), Duration::ZERO)?;
                go(&v, h!("Scale.Y"), None, 0.78, cx.motion.feedback(), Duration::ZERO)
            }
            Poke::Down => scale(&v, None, 0.8, cx.motion.feedback(), Duration::ZERO),
            Poke::Up => scale(&v, None, 1.0, cx.motion.bounce(), Duration::ZERO),
            Poke::Hop(_) if cx.motion.hop().is_zero() => scale(&v, None, 1.0, cx.motion.bounce(), Duration::ZERO),
            // Tactile macOS dock bounce on launch / restore.
            Poke::Hop(high) if high >= LEAP - 0.5 => play::icon_bounce(&v, bottom, cx.motion.bounce()),
            // A smaller hop takes less time.
            Poke::Hop(high) => play::hop(&v, high * up, cx.motion.hop().mul_f32((high / LEAP).sqrt().min(1.0))),
            Poke::Dip => play::dip(&v, 7.0 * up, cx.motion.bounce()),
        }
    }
    /// Icons rise together in a tight, symmetrical center-out wave (never staggered jumping).
    pub fn emerge(&self, cx: &Cx, center_x: f32, after: Duration) -> Result<()> {
        let down = if cx.st.cfg.bar.edge == Edge::Bottom { 12.0 } else { -12.0 } * cx.scale;
        let sprites: Vec<_> = self.sprites.values().filter(|l| l.sprite.magnify).collect();
        let max_far = sprites.iter().map(|l| (l.sprite.r.cx() - center_x).abs()).fold(1.0f32, f32::max);
        for l in sprites {
            let Some(pic) = &l.pic else { continue };
            let far = (l.sprite.r.cx() - center_x).abs();
            let t = (far / max_far).clamp(0.0, 1.0);
            let icon_delay = after + cx.motion.center_wave(far * 0.45);
            let on = cx.motion.center_emerge(t);
            go(&pic.layer.visual, h!("Offset.Y"), on.map(|_| down), 0.0, on, icon_delay)?;
            scale(&pic.layer.visual, on.map(|_| 0.86), 1.0, on, icon_delay)?;
        }
        Ok(())
    }
    /// Visual response of the Start mark while Start is open: Smooth's 4-drop mark rotates 90°,
    /// while the Windows grid icon gives a subtle spring scale pulse so it stays upright.
    pub fn turn(&mut self, cx: &Cx, on: bool) -> Result<()> {
        if std::mem::replace(&mut self.turned, on) == on {
            return Ok(());
        }
        let Some(live) = self.sprites.values().find(|l| matches!(l.sprite.draw, Drawn::Mark(_))) else { return Ok(()) };
        let Some(pic) = live.pic.as_ref() else { return Ok(()) };
        match live.sprite.draw {
            Drawn::Mark(lumo_core::config::StartIcon::Smooth) => {
                go(&pic.layer.visual, h!("RotationAngleInDegrees"), None, if on { 90.0 } else { 0.0 }, cx.motion.panel(), Duration::ZERO)
            }
            _ => {
                go(&pic.layer.visual, h!("RotationAngleInDegrees"), None, 0.0, None, Duration::ZERO)?;
                scale(&pic.layer.visual, None, if on { 0.90 } else { 1.0 }, cx.motion.panel(), Duration::ZERO)
            }
        }
    }

    /// A place gives way under the finger and lights up from there; `None` when it is let go.
    pub fn press(&mut self, cx: &Cx, p: Place, at: Option<(f32, f32)>) -> Result<()> {
        let k = cx.scale;
        let frame = match p {
            Place::Chrome(_) => self.hover.as_ref(),
            Place::Body(_) => self.body.as_ref().map(|b| &b.hover),
        };
        if let Some(f) = frame {
            let (by, on) = if at.is_some() { (2.0 * k, cx.motion.feedback()) } else { (0.0, cx.motion.bounce()) };
            f.squeeze(by, on)?;
        }
        let time = cx.motion.bloom();
        let Some(((x, y), (r, q))) = at.zip(self.spot(p).and_then(|s| Some((s.r, s.glow?)))).filter(|_| !time.is_zero()) else { return Ok(()) };
        let c = cx.st.pal.glow;
        let light = c.alpha((c.a * 3.2).min(0.5));
        // Above what is painted, below what moves.
        let (host, above, x, y): (_, Visual, _, _) = match (p, &self.body) {
            (Place::Body(_), Some(b)) => (b.scroller.clone(), b.hover.visual.cast()?, x - b.area.x, y - b.area.y + b.scroll_pos()),
            _ => (self.root.clone(), self.chrome_host.cast()?, x, y),
        };
        let v = play::bloom(cx.gfx, px(r, k), q * k, (x * k, y * k), light, time)?;
        host.Children()?.InsertAbove(&v, &above)?;
        self.gone.push((host, v.cast()?, Instant::now() + time));
        Ok(())
    }

    pub fn levels(&self, v: &[f32; 5], time: Duration) {
        if let Some(w) = &self.wave {
            let _ = w.2.set(v, time);
        }
    }
    pub fn has_wave(&self) -> bool {
        self.wave.is_some()
    }

    /// What is at a point of the page. Later spots lie on top of earlier ones.
    pub fn hit(&self, x: f32, y: f32) -> Option<Place> {
        if let Some(b) = self.body.as_ref().filter(|b| b.area.contains(x, y)) {
            let (bx, by) = (x - b.area.x, y - b.area.y + b.scroll_pos());
            return b.out.spots.iter().rposition(|s| s.r.contains(bx, by)).map(Place::Body);
        }
        self.out.spots.iter().rposition(|s| s.r.contains(x, y)).map(Place::Chrome)
    }
    pub fn spot(&self, p: Place) -> Option<&Spot> {
        match p {
            Place::Chrome(i) => self.out.spots.get(i),
            Place::Body(i) => self.body.as_ref()?.out.spots.get(i),
        }
    }
    /// Where a spot is on the page, scrolling included.
    pub fn place(&self, p: Place) -> Option<Rect> {
        let r = self.spot(p)?.r;
        Some(match (p, &self.body) {
            (Place::Body(_), Some(b)) => r.offset(b.area.x, b.area.y - b.scroll_pos()),
            _ => r,
        })
    }
    /// Whether something in the scrolled part can be seen.
    pub fn in_view(&self, r: Rect) -> bool {
        self.body.as_ref().is_none_or(|b| r.bottom() > b.area.y + 2.0 && r.y < b.area.bottom() - 2.0)
    }
    /// All places in reading order: what is above the scrolled part, the part itself, the rest.
    pub fn order(&self) -> Vec<Place> {
        let chrome = (0..self.out.spots.len()).map(Place::Chrome);
        let Some(b) = &self.body else { return chrome.collect() };
        let (top, bottom): (Vec<_>, Vec<_>) = chrome.partition(|p| matches!(p, Place::Chrome(i) if self.out.spots[*i].r.y < b.area.y));
        top.into_iter().chain((0..b.out.spots.len()).map(Place::Body)).chain(bottom).collect()
    }
    /// The place of a field's text on the page and the size of its letters.
    pub fn edit(&self, f: Field) -> Option<(Rect, f32)> {
        let find = |o: &Out| o.edits.iter().find(|e| e.0 == f).map(|e| (e.1, e.2));
        find(&self.out).or_else(|| {
            let b = self.body.as_ref()?;
            find(&b.out).map(|(r, s)| (r.offset(b.area.x, b.area.y - b.scroll_pos()), s))
        })
    }
    /// The caret on the page, for input methods.
    pub fn caret(&self) -> Option<Rect> {
        self.out.caret.or_else(|| {
            let b = self.body.as_ref()?;
            b.out.caret.map(|r| r.offset(b.area.x, b.area.y - b.scroll_pos()))
        })
    }

    pub fn hover(&mut self, cx: &Cx, p: Option<Place>) -> Result<()> {
        let k = cx.scale;
        let venom = cx.st.cfg.bar.venom;
        let glow = p.and_then(|p| self.spot(p).filter(|s| !s.no_hover_plate).and_then(|s| Some((p, s.r, s.glow?))));
        let time = cx.motion.content_in().mul_f32(0.6);
        let glide_sp = cx.motion.hover_glide();
        // Resolve the most recent hovered rect in page physical pixels so hover glides seamlessly
        // across unequal-width controls, button gaps (<=260 ms), AND Chrome <-> Body boundaries!
        let prev_chrome = self.hover.as_ref().and_then(Frame::at);
        let prev_body = self
            .body
            .as_ref()
            .and_then(|b| b.hover.at().map(|r| body_to_page_px(r, b.area, b.scroll_pos(), k)));
        let prev_page = prev_chrome.or(prev_body).or_else(|| {
            self.last_hover_page_rect
                .filter(|(_, t)| t.elapsed() <= Duration::from_millis(260))
                .map(|(r, _)| r)
        });
        let move_frame = |f: &Frame, r: Rect, q: f32| -> Result<()> {
            if venom && glide_sp.is_some() {
                f.go_venom(r, q * k, cx.motion.venom_lead(), cx.motion.venom_trail(), time)
            } else {
                f.go(r, q * k, glide_sp, time)
            }
        };
        let mut done = [false; 2];
        match glow {
            Some((Place::Chrome(_), r, q)) => {
                if self.hover.is_none() {
                    let f = Frame::new(cx.gfx, (self.size.w, self.size.h), 0.0, cx.st.pal.glow)?;
                    self.root.Children()?.InsertAbove(&f.visual, &self.chrome_host)?;
                    self.hover = Some(f);
                }
                let target_px = px(r, k);
                let f = self.hover.as_ref().unwrap();
                if f.at().is_none() {
                    if let Some(seed) = prev_page.filter(|old| should_glide_hover(*old, target_px, k)) {
                        f.seed_at(seed)?;
                    }
                }
                move_frame(f, target_px, q)?;
                self.last_hover_page_rect = Some((target_px, Instant::now()));
                done[0] = true;
            }
            Some((Place::Body(_), r, q)) => {
                if let Some(b) = &self.body {
                    let target_px = px(r, k);
                    let target_page = body_to_page_px(target_px, b.area, b.scroll_pos(), k);
                    if b.hover.at().is_none() {
                        if let Some(seed_page) = prev_page.filter(|old| should_glide_hover(*old, target_page, k)) {
                            let seed_body = page_to_body_px(seed_page, b.area, b.scroll_pos(), k);
                            b.hover.seed_at(seed_body)?;
                        }
                    }
                    move_frame(&b.hover, target_px, q)?;
                    self.last_hover_page_rect = Some((target_page, Instant::now()));
                    done[1] = true;
                }
            }
            None => {}
        }
        if let Some(f) = self.hover.as_ref().filter(|_| !done[0]) {
            f.hide(time)?;
        }
        if let Some(b) = self.body.as_ref().filter(|_| !done[1]) {
            b.hover.hide(time)?;
        }
        Ok(())
    }

    /// The frame that shows where the keyboard is.
    pub fn focus(&mut self, cx: &Cx, w: &What, p: Option<Place>) -> Result<()> {
        if let Some(f) = &self.focus {
            f.hide(Duration::ZERO)?;
        }
        if let Some(f) = self.body.as_ref().and_then(|b| b.focus.as_ref()) {
            f.hide(Duration::ZERO)?;
        }
        let Some((p, r, q)) = p.and_then(|p| self.spot(p).map(|s| (p, s.r, s.glow.unwrap_or(10.0)))) else { return Ok(()) };
        let k = cx.scale;
        let pal = cx.st.palette_for(w);
        let make = |w: f32, h: f32| Frame::new(cx.gfx, (w, h), (2.0 * k).round(), pal.text);
        match p {
            Place::Chrome(_) => {
                if self.focus.is_none() {
                    let f = make(self.size.w, self.size.h)?;
                    self.root.Children()?.InsertAtTop(&f.visual)?;
                    self.focus = Some(f);
                }
                self.focus.as_ref().unwrap().go(px(r, k), q * k, None, Duration::ZERO)
            }
            Place::Body(_) => {
                let Some(b) = &mut self.body else { return Ok(()) };
                if b.focus.is_none() {
                    let f = make(b.area.w * k, b.total * k)?;
                    b.scroller.Children()?.InsertAtTop(&f.visual)?;
                    b.focus = Some(f);
                }
                b.focus.as_ref().unwrap().go(px(r, k), q * k, None, Duration::ZERO)?;
                b.show(cx, w, r)
            }
        }
    }

    /// Bring what is selected in the scrolled part into view.
    pub fn reveal(&mut self, cx: &Cx, w: &What) -> Result<()> {
        match self.body.as_mut().and_then(|b| Some((b.out.ring?.0, b))) {
            Some((r, b)) => b.show(cx, w, r),
            None => Ok(()),
        }
    }
    /// Current vertical scroll offset of `Body` in DIPs (`0.0` when unscrolled / no body).
    pub fn body_scroll(&self) -> f32 {
        self.body.as_ref().map_or(0.0, Body::scroll_pos)
    }
    /// Returns whether there was anything to scroll. Uses inertial `ScrollSpring` so wheel ticks
    /// glide effortlessly and never jump across background data refreshes.
    pub fn scroll(&mut self, cx: &Cx, w: &What, by: f32) -> Result<bool> {
        match self.body.as_mut().filter(|b| b.limit() > 0.0) {
            Some(b) => b.wheel(cx, w, by).map(|_| true),
            None => Ok(false),
        }
    }

    fn leave(&self, time: Duration, spring: Option<Spring>) -> Result<()> {
        self.leave_toward(time, (0.5, 0.5), 0.0, spring)
    }
    fn leave_toward(&self, time: Duration, anchor: (f32, f32), dy: f32, spring: Option<Spring>) -> Result<()> {
        fade(&self.pin_root, None, 0.0, time, Duration::ZERO)?;
        fade(&self.pin_above, None, 0.0, time, Duration::ZERO)?;
        if !time.is_zero() {
            for v in [&self.root, &self.above] {
                v.SetCenterPoint(Vector3 { X: self.size.w * anchor.0, Y: self.size.h * anchor.1, Z: 0.0 })?;
                if spring.is_some() {
                    scale(v, None, 0.92, spring, Duration::ZERO)?;
                    if dy != 0.0 {
                        go(v, h!("Offset.Y"), None, dy, spring, Duration::ZERO)?;
                    }
                } else {
                    zoom(v, None, 0.94, time)?;
                }
            }
        }
        Ok(())
    }
    fn remove(&self, glass: &Glass) {
        let _ = glass.content.Children().and_then(|c| c.Remove(&self.pin_root));
        let _ = glass.above.Children().and_then(|c| c.Remove(&self.pin_above));
    }
    fn tick(&mut self, now: Instant) -> Option<Instant> {
        // Touching the compositor without need would wake this thread again, forever.
        self.gone.retain(|(host, v, t)| {
            if now >= *t {
                let _ = host.Children().and_then(|c| c.Remove(v));
            }
            now < *t
        });
        self.dust.retain_mut(|(host, d, t)| {
            if now >= *t {
                let _ = host.Children().and_then(|c| c.Remove(&d.visual));
                d.release();
            }
            now < *t
        });
        let root = &self.root;
        self.old_bodies.retain(|(old, t)| {
            if now >= *t {
                let _ = root.Children().and_then(|c| c.Remove(&old.clip));
            }
            now < *t
        });
        let b = self.body.as_mut().and_then(|b| b.tick(now));
        self.gone
            .iter()
            .map(|g| g.2)
            .chain(self.dust.iter().map(|d| d.2))
            .chain(self.old_bodies.iter().map(|o| o.1))
            .chain(b)
            .min()
    }
}

pub struct Surface {
    pub what: What,
    key: views::Key,
    /// The list under the chrome changed since anyone asked: places have new numbers.
    pub swapped: bool,
    pub glass: Glass,
    pub page: Page,
    old: Vec<(Page, Instant)>,
    /// Where it is or is heading, in units of the interface.
    pub rect: Rect,
    /// Whether `play::working_pulse` is currently active on `self.page.root` (0% idle wakeups).
    working_pulse: bool,
}

impl Surface {
    /// `anchor`: the point that stays while the glass grows.
    pub fn new(cx: &Cx, style: &GlassStyle, overlay: (f32, f32), what: &What, r: Rect, anchor: (f32, f32)) -> Result<Surface> {
        let glass = Glass::new(cx.gfx, overlay)?;
        if matches!(what, What::Menu(_)) {
            glass.over()?;
        }
        let pal = cx.st.palette_for(what);
        glass.style(style, &pal)?;
        glass.set_anchor(anchor.0, anchor.1)?;
        let mut s = Surface {
            what: what.clone(),
            key: views::key(cx.st, what),
            swapped: false,
            page: Page::new(cx, &glass)?,
            glass,
            old: vec![],
            rect: r,
            working_pulse: false,
        };
        s.glass.move_to(s.shape(cx, r), None)?;
        s.page.paint(cx, &s.glass, what, r, false)?;
        let bands_active = s.page.cascaded && !cx.motion.reduced;
        if !bands_active {
            let ent = s.page.out.entrance.filter(|e| e.is_active()).or_else(|| {
                (!matches!(what, What::Island(_) | What::Menu(_) | What::Tip(_) | What::Carried(_)))
                    .then(|| Entrance::new(0, 18.0, 0.95))
            });
            if let Some(ent) = ent {
                let boosted = Entrance::new(ent.stagger_ms, ent.rise_px.max(18.0), ent.from_scale.min(0.95));
                for v in [&s.page.root, &s.page.above] {
                    let _ = v.SetCenterPoint(Vector3 { X: s.page.size.w * anchor.0, Y: s.page.size.h * anchor.1, Z: 0.0 });
                    let vis: Visual = v.cast()?;
                    let _ = enter_visual(&vis, boosted, cx.scale, cx.motion.card_enter(), cx.motion.content_in());
                }
            }
        }
        Ok(s)
    }
    fn shape(&self, cx: &Cx, r: Rect) -> Shape {
        Shape { rect: px(r, cx.scale), radius: views::radius(cx.st, &self.what, r.h) * cx.scale }
    }
    /// Show `what` at `r`. Paints only when `dirty` touches what is shown.
    pub fn update(&mut self, cx: &Cx, what: &What, r: Rect, dirty: u32, spring: Option<Spring>) -> Result<()> {
        self.update_fluid(cx, what, r, dirty, spring, None, true)
    }
    /// Show `what` at `r`, optionally lagging one axis behind the other for a liquid morph.
    #[allow(clippy::too_many_arguments)]
    pub fn update_fluid(&mut self, cx: &Cx, what: &What, r: Rect, dirty: u32, spring: Option<Spring>, secondary: Option<Spring>, grow_h_leads: bool) -> Result<()> {
        let key = views::key(cx.st, what);
        let mut change = views::change(&self.key, &key);
        let other = self.what != *what;
        if change == views::Change::InPlace && other && !views::flows(&self.what, what) {
            change = views::Change::Page;
        }
        let is_toast_swap = change == views::Change::Page
            && (matches!(what, What::Toast)
                || (matches!(what, What::Island(lumo_core::config::Island::Pill)) && cx.st.pill() == crate::state::Pill::Toast));
        let pal = cx.st.palette_for(what);
        let prev_what = self.what.clone();
        let closing_to_island = !matches!(prev_what, What::Island(_)) && matches!(what, What::Island(_));
        self.what = what.clone();
        let sized = (px(r, cx.scale).w, px(r, cx.scale).h) != (self.page.size.w, self.page.size.h);
        if change == views::Change::Content {
            // The chrome is painted again where it stands; only the list cross-fades.
            self.key = key;
            self.swapped = true;
            self.page.paint(cx, &self.glass, what, r, true)?;
        } else if change == views::Change::Page {
            self.key = key;
            let ring = self.page.ring.as_ref().and_then(|f| f.at());
            let mut next = Page::new(cx, &self.glass)?;
            // The selection frame crosses over from the old page.
            if let Some(at) = ring {
                let f = Frame::new(cx.gfx, (px(r, cx.scale).w, px(r, cx.scale).h), (2.0 * cx.scale).round(), pal.accent)?;
                f.go(at, 12.0 * cx.scale, None, Duration::ZERO)?;
                next.root.Children()?.InsertAtTop(&f.visual)?;
                next.pin_size(&self.glass, px(r, cx.scale))?;
                next.ring = Some(f);
            }
            next.paint(cx, &self.glass, what, r, false)?;
            let (out, into) = (cx.motion.content_out(), cx.motion.content_in());
            let was = std::mem::replace(&mut self.page, next);
            if is_toast_swap && !into.is_zero() {
                // Same-card multi-notification bounce swap: tactile elastic slide & spring pop on the same pill.
                let next_root: Visual = self.page.root.cast()?;
                let next_above: Visual = self.page.above.cast()?;
                let old_root: Visual = was.root.cast()?;
                let old_above: Visual = was.above.cast()?;
                play::crossfade_slide(&next_root, Some(&old_root), 0.0, 14.0 * cx.scale, cx.motion.notify(), into, out)?;
                play::crossfade_slide(&next_above, Some(&old_above), 0.0, 14.0 * cx.scale, cx.motion.notify(), into, out)?;
            } else if closing_to_island && !into.is_zero() {
                // Smooth exact reverse tuck back into the island: leaving panel glides toward the anchor
                // edge while the restored island cross-fades cleanly in place with zero premature bounce!
                let (ax, ay) = self.glass.anchor();
                let out_close = out.mul_f32(1.45);
                let dy_out = if ay > 0.7 {
                    16.0 * cx.scale
                } else if ay < 0.3 {
                    -16.0 * cx.scale
                } else {
                    0.0
                };
                for v in [&self.page.root, &self.page.above] {
                    fade(v, Some(0.0), 1.0, into, out_close.mul_f32(0.50))?;
                }
                was.leave_toward(out_close, (ax, ay), dy_out, cx.motion.retreat())?;
            } else {
                if !into.is_zero() {
                    let (ax, ay) = self.glass.anchor();
                    let horiz = if matches!(what, What::Quick(crate::state::Quick::Look)) && cx.st.look_dir != 0 {
                        cx.st.look_dir as f32 * 46.0 * cx.scale
                    } else {
                        0.0
                    };
                    let page_entrance = self.page.out.entrance.filter(|e| e.is_active()).or_else(|| {
                        (horiz == 0.0 && !matches!(what, What::Island(_) | What::Menu(_) | What::Tip(_) | What::Carried(_)))
                            .then(|| Entrance::new(0, 18.0, 0.95))
                    });
                    let bands_active = self.page.cascaded && !cx.motion.reduced;
                    if bands_active && horiz == 0.0 {
                        // Individual chrome & body bands already stagger in smoothly with GPU springs;
                        // leave `page.root` & `page.above` crisp at full opacity so bands never double-fade.
                    } else if let Some(ent) = page_entrance.filter(|_| horiz == 0.0) {
                        // ALWAYS bounce `page.root` & `page.above` up visibly on fresh open / page switch
                        // (even when `Drawn::EnterCard` sprites also fire secondary staggered pops!).
                        let boosted = Entrance::new(ent.stagger_ms, ent.rise_px.max(18.0), ent.from_scale.min(0.95));
                        let sp = if matches!(what, What::Call) { cx.motion.notify() } else { cx.motion.card_enter() };
                        for v in [&self.page.root, &self.page.above] {
                            v.SetCenterPoint(Vector3 { X: self.page.size.w * ax, Y: self.page.size.h * ay, Z: 0.0 })?;
                            let vis: Visual = v.cast()?;
                            enter_visual(&vis, boosted, cx.scale, sp, into)?;
                        }
                    } else {
                        let slide = if horiz != 0.0 {
                            0.0
                        } else if ay > 0.7 {
                            18.0 * cx.scale
                        } else if ay < 0.3 {
                            -18.0 * cx.scale
                        } else {
                            0.0
                        };
                        let is_pill_alert = matches!(what, What::Island(lumo_core::config::Island::Pill | lumo_core::config::Island::Activity))
                            && (matches!(cx.st.pill(), crate::state::Pill::Toast | crate::state::Pill::Code) || cx.st.active_live().is_some());
                        let page_spring = if is_pill_alert {
                            cx.motion.notify()
                        } else if matches!(what, What::Home | What::Start | What::Tools | What::Spaces | What::EditSpace | What::Settings(_)) {
                            cx.motion.card_enter()
                        } else {
                            cx.motion.panel()
                        };
                        for v in [&self.page.root, &self.page.above] {
                            fade(v, Some(0.0), 1.0, into, out.mul_f32(0.20))?;
                            v.SetCenterPoint(Vector3 { X: self.page.size.w * ax, Y: self.page.size.h * ay, Z: 0.0 })?;
                            if page_spring.is_some() {
                                scale(v, Some(if horiz != 0.0 { 0.94 } else { 0.92 }), 1.0, page_spring, Duration::ZERO)?;
                                if horiz != 0.0 {
                                    go(v, h!("Offset.X"), Some(horiz), 0.0, page_spring, Duration::ZERO)?;
                                } else if slide != 0.0 {
                                    go(v, h!("Offset.Y"), Some(slide), 0.0, page_spring, Duration::ZERO)?;
                                }
                            } else {
                                zoom(v, Some(0.95), 1.0, into * 3)?;
                            }
                        }
                    }
                }
                was.leave(out, cx.motion.retreat())?;
            }
            self.working_pulse = false;
            self.old.push((was, Instant::now() + out));
        } else if sized || other || dirty & views::topics(what) != 0 {
            self.page.paint(cx, &self.glass, what, r, false)?;
        }
        self.rect = r;
        if is_toast_swap {
            self.glass.morph_to(self.shape(cx, r), spring, secondary, 0.955)
        } else {
            self.glass.move_to_fluid(self.shape(cx, r), spring, secondary, grow_h_leads)
        }
    }
    /// Directional horizontal spring nudge (e.g. Alt+Tab CoverFlow carousel step).
    pub fn nudge_x(&self, dx: f32, spring: Option<Spring>) -> Result<()> {
        let Some(s) = spring else { return Ok(()) };
        self.page.root.SetCenterPoint(Vector3 { X: self.page.size.w * 0.5, Y: self.page.size.h * 0.5, Z: 0.0 })?;
        go(&self.page.root, h!("Offset.X"), Some(dx), 0.0, Some(s), Duration::ZERO)?;
        scale(&self.page.root, Some(0.965), 1.0, Some(s), Duration::ZERO)
    }
    /// Toggle the GPU-only AI working breathing pulse on `self.page.root` (only restarts on state
    /// transitions so idle surfaces consume strictly 0% GPU/CPU wakeups).
    pub fn set_working_pulse(&mut self, active: bool) -> Result<()> {
        if self.working_pulse == active {
            return Ok(());
        }
        self.working_pulse = active;
        self.page.root.SetCenterPoint(Vector3 { X: self.page.size.w * 0.5, Y: self.page.size.h * 0.5, Z: 0.0 })?;
        play::working_pulse(&self.page.root.cast()?, active)
    }
    /// Butter-smooth horizontal page swipe entrance (`dir > 0` next from right, `dir < 0` prev from left)
    /// for Quick Settings, Start, Mail folders, and paginated panels.
    #[allow(dead_code)]
    pub fn swipe_page(&self, dir: i8, motion: Motion) -> Result<()> {
        if dir == 0 {
            return Ok(());
        }
        let sp = motion.page_swipe();
        let w = self.page.size.w;
        play::page_swipe_in(&self.page.root.cast()?, dir, w, sp)?;
        play::page_swipe_in(&self.page.above.cast()?, dir, w, sp)
    }
    /// Update surface palette/pack brushes and repaint cleanly in place without tearing down animations.
    pub fn restyle_in_place(&mut self, cx: &Cx, style: &GlassStyle) -> Result<()> {
        let pal = cx.st.palette_for(&self.what);
        self.glass.style(style, &pal)?;
        if let Some(f) = &self.page.hover {
            let _ = f.color(cx.gfx, pal.glow);
        }
        if let Some(f) = &self.page.ring {
            let _ = f.color(cx.gfx, pal.accent);
        }
        if let Some(b) = &self.page.body {
            let _ = b.hover.color(cx.gfx, pal.glow);
            if let Some(f) = &b.ring {
                let _ = f.color(cx.gfx, pal.accent);
            }
        }
        let what = self.what.clone();
        self.page.paint(cx, &self.glass, &what, self.rect, false)
    }
    /// Colours or sizes changed: start over, without a transition.
    pub fn redo(&mut self, cx: &Cx, style: &GlassStyle) -> Result<()> {
        self.glass.style(style, &cx.st.pal)?;
        for (p, _) in self.old.drain(..) {
            p.remove(&self.glass);
        }
        let mut next = Page::new(cx, &self.glass)?;
        next.paint(cx, &self.glass, &self.what, self.rect, false)?;
        if let (Some(b), Some(old)) = (&mut next.body, &self.page.body) {
            b.resume(cx, &self.what, old.scroll_pos())?;
        }
        self.working_pulse = false;
        std::mem::replace(&mut self.page, next).remove(&self.glass);
        Ok(())
    }
    /// A point of the overlay as a point of the page, if it is on this glass.
    pub fn local(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        self.rect.contains(x, y).then_some((x - self.rect.x, y - self.rect.y))
    }
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let glass = &self.glass;
        self.old.retain(|(p, t)| {
            if now >= *t {
                p.remove(glass);
            }
            now < *t
        });
        if self.old.is_empty() && self.old.capacity() > 4 {
            self.old.shrink_to_fit();
        }
        let a = self.glass.tick(now).ok().flatten();
        let b = self.page.tick(now);
        self.old.iter().map(|o| o.1).chain(a).chain(b).min()
    }
}

/// Whether hovering from `from` to `to` (both in page physical pixels) should glide smoothly.
/// Smooth glides universally across ANY two buttons, cards, tiles, or tabs within the same panel
/// regardless of width, height, or alignment.
fn should_glide_hover(from: Rect, to: Rect, k: f32) -> bool {
    (from.cx() - to.cx()).hypot(from.cy() - to.cy()) < 1600.0 * k.max(1.0)
}

/// Convert a body-scroller local physical-pixel rect into page physical pixels.
fn body_to_page_px(r: Rect, body_area: Rect, scroll_pos: f32, k: f32) -> Rect {
    r.offset(body_area.x * k, (body_area.y - scroll_pos) * k)
}

/// Convert a page physical-pixel rect into body-scroller local physical pixels.
fn page_to_body_px(r: Rect, body_area: Rect, scroll_pos: f32, k: f32) -> Rect {
    r.offset(-body_area.x * k, (-body_area.y + scroll_pos) * k)
}

fn strips_cover_range(last_range: Option<(i32, i32)>, want: (i32, i32), has_strip: impl Fn(i32) -> bool) -> bool {
    last_range == Some(want) && (want.0..=want.1).all(has_strip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn universal_hover_glides_across_unequal_sizes_and_chrome_body_boundary() {
        // Unequal-width, non-collinear controls (e.g. wide Wi-Fi card -> small icon button) ALWAYS glide!
        let wifi_card = rect(14.0, 60.0, 170.0, 64.0);
        let tiny_btn = rect(312.0, 18.0, 28.0, 28.0);
        assert!(should_glide_hover(wifi_card, tiny_btn, 1.5));

        // Chrome <-> Body coordinate handoff is exact inverse across DPI & scroll offsets.
        let area = rect(14.0, 120.0, 340.0, 260.0);
        let scroll = 48.0;
        let k = 1.5;
        let body_local = rect(8.0, 92.0, 100.0, 44.0);
        let page = body_to_page_px(body_local, area, scroll, k);
        let back = page_to_body_px(page, area, scroll, k);
        assert!((back.x - body_local.x).abs() < 1e-3);
        assert!((back.y - body_local.y).abs() < 1e-3);
        assert!((back.w - body_local.w).abs() < 1e-3);
        assert!((back.h - body_local.h).abs() < 1e-3);
    }

    #[test]
    fn mail_state_isolates_folders_and_scopes_unread_only_to_inbox() {
        use lumo_platform::mail::{MailFolder, Message};
        let msg = |uid: u32, folder: MailFolder, unread: bool| Message {
            uid,
            account: "a@b.com".into(),
            from_name: "Sender".into(),
            from_email: "s@b.com".into(),
            subject: format!("Sub {uid}"),
            snippet: String::new(),
            at: 100,
            unread,
            starred: folder == MailFolder::Starred,
            folder,
        };
        let mut ms = crate::state::MailState::default();
        ms.set_folder_messages(MailFolder::Inbox, vec![msg(1, MailFolder::Inbox, true), msg(2, MailFolder::Inbox, false)]);
        ms.set_folder_messages(MailFolder::Sent, vec![msg(10, MailFolder::Sent, false)]);
        ms.unread_only = true;
        // Inbox respects unread_only.
        assert_eq!(ms.visible_messages().iter().map(|m| m.uid).collect::<Vec<_>>(), vec![1]);
        // Switching to Sent NEVER leaks Inbox emails and NEVER hides read Sent emails!
        ms.folder = MailFolder::Sent;
        assert_eq!(ms.visible_messages().iter().map(|m| m.uid).collect::<Vec<_>>(), vec![10]);
        // Switching to an uncached folder (Trash) returns empty while syncing — NEVER Inbox!
        ms.folder = MailFolder::Trash;
        assert!(ms.visible_messages().is_empty());
    }
    #[test]
    fn card_gap_cuts_meet_pixel_exact_with_no_gap_or_overlap() {
        for screen in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 3.0] {
            for size in [0.88, 1.0, 1.14, 1.3] {
                let k: f32 = screen * size;
                let total = 913.3;
                // Unsorted, too close, outside and not-finite breaks are all tamed.
                let breaks = [412.4, 120.7, 121.9, 700.2, f32::NAN, 2.0, 912.0, 270.1];
                let px = snap_cuts(&breaks, total * k, k);
                assert!(!px.is_empty() && px.len() <= MAX_CUTS);
                for pair in px.windows(2) {
                    assert!(pair[1] - pair[0] >= (MIN_CUT_GAP * k).ceil(), "cuts too close at {k}");
                }
                assert!(px.iter().all(|c| *c == c.round() && *c > 0.0 && *c < total * k));
                let cuts: Vec<f32> = px.iter().map(|c| c / k).collect();
                let n = cuts.len() as i32 + 1;
                let mut at_px = 0.0;
                for i in 0..n {
                    let (y, h) = strip_at(&cuts, i, total, k);
                    assert_eq!((y * k).round(), at_px, "strip {i} must start where the last ended at {k}");
                    at_px = (y * k).round() + (h * k).ceil();
                    if i + 1 < n {
                        assert_eq!(at_px, px[i as usize], "strip {i} must end on its cut at {k}");
                    } else {
                        assert!(at_px >= (total * k).floor(), "last strip must reach the end at {k}");
                    }
                }
            }
        }
        assert!(snap_cuts(&[], 900.0, 1.5).is_empty());
    }
    #[test]
    fn strips_meet_without_sharing_a_pixel() {
        for screen in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 3.0] {
            for size in [0.88, 1.0, 1.14, 1.3] {
                let k: f32 = screen * size;
                for i in 0..20 {
                    let (y, h) = strip(i, 1e5, k);
                    let next = strip(i + 1, 1e5, k).0;
                    assert_eq!((y * k).round() + (h * k).ceil(), (next * k).round(), "strip {i} at {k}");
                    assert!(((y * k) - (y * k).round()).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn page_transition_preserves_glass_pin_and_runs_countdown() {
        use lumo_compose::Backdrop;
        use lumo_core::config::Island;
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let gfx = Gfx::new().unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.cfg.bar.venom = true;
        let lens = Lens::new(&gfx).unwrap();
        let style = GlassStyle::new(&gfx, Backdrop::Solid, 1.0, 1.0).unwrap();
        let motion = Motion::default();
        let ctx = Ctx { apps: 6, monitor: 1, w: 1920.0, h: 1080.0 };
        let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
        let mut s = Surface::new(&cx, &style, (1920.0, 1080.0), &What::Island(Island::Pill), rect(800.0, 1030.0, 240.0, 42.0), (0.5, 1.0)).unwrap();

        // Transition Pill -> Home -> Tools -> Music with venom slide/scale animations active.
        for (what, r) in [
            (What::Home, rect(750.0, 460.0, 412.0, 612.0)),
            (What::Tools, rect(760.0, 576.0, 384.0, 496.0)),
            (What::Music, rect(770.0, 576.0, 360.0, 496.0)),
        ] {
            let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
            s.update_fluid(&cx, &what, r, views::topic::ALL, motion.panel(), motion.morph_lag(), true).unwrap();
            assert_ne!(s.page.pin_root, s.page.root, "pin_root must stay distinct from animated root");
            assert_ne!(s.page.pin_above, s.page.above, "pin_above must stay distinct from animated above");
            assert_eq!(s.page.root.Parent().unwrap().cast::<ContainerVisual>().unwrap(), s.page.pin_root);
            assert_eq!(s.page.above.Parent().unwrap().cast::<ContainerVisual>().unwrap(), s.page.pin_above);
        }

        // Transition to standalone What::Toast with GPU Countdown ring, hover-pause, resume, and same-card swap.
        let note = lumo_platform::notify::Note { id: 7, app: "Mail".into(), aumid: "Mail".into(), title: "Olek".into(), body: "Lunch?".into(), at: 10, face: None, link: None };
        st.toast = Some(crate::state::Toast::new(note, Duration::from_secs(6), crate::state::To::Sender));
        let toast_r = rect(1546.0, 912.0, 360.0, 114.0);
        {
            let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
            s.update_fluid(&cx, &What::Toast, toast_r, views::topic::ALL, motion.notify(), motion.morph_lag(), true).unwrap();
            assert!(s.page.countdown.is_some());
            assert!(!s.page.countdown.as_ref().unwrap().2);
        }
        st.toast.as_mut().unwrap().pause(Instant::now());
        {
            let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
            s.update_fluid(&cx, &What::Toast, toast_r, views::topic::PILL | views::topic::NOTES, motion.notify(), None, false).unwrap();
            assert!(s.page.countdown.as_ref().unwrap().2, "countdown must pause on hover");
        }
        st.toast.as_mut().unwrap().resume(Instant::now());
        {
            let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
            s.update_fluid(&cx, &What::Toast, toast_r, views::topic::PILL | views::topic::NOTES, motion.notify(), None, false).unwrap();
            assert!(!s.page.countdown.as_ref().unwrap().2, "countdown must resume after hover");
        }
    }

    #[test]
    fn live_call_body_sprites_and_pack_restyle_in_place_work_cleanly() {
        use lumo_compose::Backdrop;
        use lumo_core::config::{Island, PanelLook};
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let gfx = Gfx::new().unwrap();
        // Deliberately simulate a Windows PC with SPI_GETCLIENTAREAANIMATION = false!
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: false, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        assert!(st.cfg.look.animations, "Smooth animations stay ON by default even when Windows animations are off");
        assert!(!st.cfg.look.outline, "glossy outline is OFF by default");
        let motion = Motion { reduced: !st.cfg.look.animations, ..Default::default() };
        assert!(!motion.reduced);
        let lens = Lens::new(&gfx).unwrap();
        let style = GlassStyle::new(&gfx, Backdrop::Solid, 1.0, 1.0).unwrap();
        let ctx = Ctx { apps: 6, monitor: 1, w: 1920.0, h: 1080.0 };

        // Settings body produces animated ToggleThumb and SegmentPill sprites inside scrolled Body.
        let mut settings = {
            let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
            Surface::new(&cx, &style, (1920.0, 1080.0), &What::Settings(crate::state::Page::Look), rect(520.0, 200.0, 880.0, 620.0), (0.5, 0.5)).unwrap()
        };
        let body = settings.page.body.as_ref().expect("Settings has a scrollable body");
        assert!(body.sprites.keys().any(|k| k.starts_with("tog:")), "toggles emit GPU sprites inside Body");
        assert!(body.sprites.keys().any(|k| k.starts_with("seg:")), "segments emit GPU sprites inside Body");

        // Switching across all 6 app-wide Design Packs via restyle_in_place keeps the page alive.
        let root_before = settings.page.root.clone();
        for pack in PanelLook::ALL {
            st.cfg.look.panel_look = *pack;
            st.pal = lumo_core::color::Palette::for_pack(true, pack.pack().default_accent(true), st.cfg.look.tint, pack.pack(), false);
            let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
            settings.restyle_in_place(&cx, &style).unwrap();
        }
        assert_eq!(settings.page.root, root_before, "in-place pack restyle must not tear down page visuals");

        // Live Xbox Party call pill (dedicated Island::Activity) & expanded What::Call panel.
        st.live_call = Some(crate::state::LiveCall {
            info: lumo_core::live::CallInfo {
                key: "demo:xbox-party".into(),
                app: "Xbox Party Chat Host".into(),
                detail: "In party".into(),
                kind: lumo_core::live::CallKind::Party,
                color: lumo_core::color::rgb(0x22c55e),
                camera: false,
            },
            activity: lumo_platform::privacy::Activity {
                key: "demo:xbox-party".into(),
                icon_key: "Microsoft.XboxGamingOverlay".into(),
                pid: 0,
                exe: String::new(),
                aumid: "Microsoft.XboxGamingOverlay".into(),
                name: "Xbox Party Chat Host".into(),
                kind: lumo_platform::privacy::ActivityKind::Party,
                camera: false,
                screen: false,
            },
            started: Instant::now() - Duration::from_secs(95),
            dismissed: false,
            demo_until: Some(Instant::now() + Duration::from_secs(30)),
        });
        assert_eq!(st.activity_pill(), Some(crate::state::ActivityPill::Call));
        let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
        let mut pill = Surface::new(&cx, &style, (1920.0, 1080.0), &What::Island(Island::Activity), rect(980.0, 1028.0, 176.0, 44.0), (0.0, 1.0)).unwrap();
        pill.update_fluid(&cx, &What::Call, rect(980.0, 500.0, 352.0, 560.0), views::topic::ALL, motion.notify(), motion.morph_lag(), true).unwrap();
    }

    #[test]
    fn multi_strip_body_preserves_and_deduplicates_spots_across_tall_panels() {
        use crate::state::Act;
        use crate::ui::Role;
        use lumo_compose::Backdrop;
        use windows::Win32::System::WinRT::*;

        // 1. Pure unit test for `merge_strip_outs`: Strip 0 spots survive Strip 1, duplicates collapse.
        let mk_spot = |x, y, w, h, label: &str| Spot {
            r: rect(x, y, w, h),
            act: Act::None,
            alt: Act::None,
            label: label.into(),
            detail: String::new(),
            role: Role::Button,
            glow: Some(12.0),
            no_hover_plate: false,
            value: 0.0,
            tip: None,
            drag: None,
            take: None,
            pic: None,
        };
        let mut map = BTreeMap::new();
        map.insert(
            0,
            Out {
                spots: vec![mk_spot(0.0, 10.0, 360.0, 98.0, "Study"), mk_spot(0.0, 460.0, 360.0, 58.0, "Keep what's open")],
                ..Default::default()
            },
        );
        map.insert(
            1,
            Out {
                spots: vec![mk_spot(0.0, 460.0, 360.0, 58.0, "Keep what's open"), mk_spot(0.0, 560.0, 360.0, 50.0, "Code")],
                ..Default::default()
            },
        );
        let merged = merge_strip_outs(&map);
        let labels: Vec<&str> = merged.spots.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, vec!["Study", "Keep what's open", "Code"]);

        // 2. Real compositor multi-strip Body test on What::Spaces (body height > 480 DIP => 2 strips).
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let gfx = Gfx::new().unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let st = State::new(Default::default(), look);
        let lens = Lens::new(&gfx).unwrap();
        let style = GlassStyle::new(&gfx, Backdrop::Solid, 1.0, 1.0).unwrap();
        let motion = Motion::default();
        let ctx = Ctx { apps: 6, monitor: 1, w: 1920.0, h: 1080.0 };
        let (sw, sh) = views::size(&st, &gfx.shared, ctx, &What::Spaces);
        let cx = Cx { gfx: &gfx, st: &st, motion, ctx, scale: 1.0, lens: &lens };
        let spaces = Surface::new(&cx, &style, (1920.0, 1080.0), &What::Spaces, rect(760.0, 400.0, sw, sh), (0.5, 1.0)).unwrap();
        let body = spaces.page.body.as_ref().expect("Spaces has scrollable body");
        assert!(body.strips.len() >= 2, "default Spaces spans >= 2 strips (total={})", body.total);
        // Every Space card in Strip 0 MUST have live spots even though Strip 1 painted after Strip 0!
        for name in ["Study", "Work", "Gaming"] {
            assert!(body.out.spots.iter().any(|s| s.label == name), "Strip 0 Space card '{name}' lost its Spot!");
        }
        assert!(body.out.spots.iter().any(|s| matches!(s.act, Act::SpaceEdit(0))), "SpaceEdit(0) spot missing!");
        assert!(body.out.spots.iter().any(|s| matches!(s.act, Act::SpaceNew)), "SpaceNew spot missing!");
        // Direct hit-test on Space 0 card coordinates inside Spaces panel must resolve to Place::Body(_).
        let hit = spaces.page.hit(body.area.x + 60.0, body.area.y + 40.0);
        assert!(matches!(hit, Some(Place::Body(_))), "clicking Study card must hit Place::Body, got {hit:?}");
    }

    #[test]
    fn full_card_spot_first_with_nested_button_second_preserves_order_and_hit_priority() {
        use crate::state::Act;
        use crate::ui::Role;

        let card_spot = Spot {
            r: rect(12.0, 20.0, 340.0, 74.0),
            act: Act::NoteOpen(1),
            alt: Act::None,
            label: "Card".into(),
            detail: String::new(),
            role: Role::Button,
            glow: Some(16.0),
            no_hover_plate: false,
            value: 0.0,
            tip: None,
            drag: None,
            take: None,
            pic: None,
        };
        let btn_spot = Spot {
            r: rect(316.0, 41.0, 26.0, 26.0),
            act: Act::NoteDismiss(1),
            alt: Act::None,
            label: "Dismiss".into(),
            detail: String::new(),
            role: Role::Button,
            glow: Some(13.0),
            no_hover_plate: false,
            value: 0.0,
            tip: None,
            drag: None,
            take: None,
            pic: None,
        };
        let mut map = BTreeMap::new();
        map.insert(0, Out { spots: vec![card_spot, btn_spot], ..Default::default() });
        let merged = merge_strip_outs(&map);
        assert_eq!(merged.spots.len(), 2);
        // Hit on left/middle/right padding of card -> hits full-width card spot (index 0).
        let hit_card = merged.spots.iter().rposition(|s| s.r.contains(345.0, 24.0));
        assert_eq!(hit_card, Some(0), "card right edge must still highlight the full 100% card");
        // Hit directly on circular X button -> nested button emitted second wins via rposition (index 1).
        let hit_btn = merged.spots.iter().rposition(|s| s.r.contains(329.0, 54.0));
        assert_eq!(hit_btn, Some(1), "circular action button inside card must win hit-testing");
    }

    #[test]
    fn notify_card_exit_distinguishes_expand_collapse_and_dismiss() {
        let mut expanded = std::collections::HashSet::new();
        let mut collapsed = std::collections::HashSet::new();

        // 1. Expanding a collapsed stack: old cover fades swiftly (never Thanos pixel dust!).
        expanded.insert("discord");
        assert_eq!(classify_notify_card_exit("discord", None, &expanded, &collapsed), NotifyExit::ExpandFade);

        // 2. Collapsing an expanded stack: child cards tuck back under stack cover.
        expanded.clear();
        collapsed.insert("discord");
        assert_eq!(classify_notify_card_exit("discord", Some(0), &expanded, &collapsed), NotifyExit::Collapse(0));
        assert_eq!(classify_notify_card_exit("discord", Some(2), &expanded, &collapsed), NotifyExit::Collapse(2));

        // 3. Dismissing a collapsed stack via X: Thanos vanish!
        collapsed.clear();
        assert_eq!(classify_notify_card_exit("discord", None, &expanded, &collapsed), NotifyExit::Vanish);

        // 4a. Dismissing 1 child inside an expanded 3-item stack (2 remain expanded): Thanos vanish!
        expanded.insert("discord");
        assert_eq!(classify_notify_card_exit("discord", Some(1), &expanded, &collapsed), NotifyExit::Vanish);

        // 4b. Dismissing 1 child inside an expanded 2-item stack (1 single card remains, no collapsed stack): Thanos vanish!
        expanded.clear();
        assert_eq!(classify_notify_card_exit("discord", Some(0), &expanded, &collapsed), NotifyExit::Vanish);
        assert_eq!(classify_notify_card_exit("discord", Some(1), &expanded, &collapsed), NotifyExit::Vanish);

        // 5. Clear all: neither set contains any group -> Thanos vanish!
        assert_eq!(classify_notify_card_exit("slack", None, &expanded, &collapsed), NotifyExit::Vanish);
        assert_eq!(classify_notify_card_exit("discord", Some(0), &expanded, &collapsed), NotifyExit::Vanish);
    }

    #[test]
    fn strip_coverage_check_catches_evicted_strip_after_again_paint() {
        let mut live = std::collections::HashSet::new();
        live.insert(0);
        assert!(!strips_cover_range(Some((0, 0)), (0, 1), |i| live.contains(&i)));
        assert!(!strips_cover_range(Some((0, 1)), (0, 1), |i| live.contains(&i)));
        live.insert(1);
        assert!(strips_cover_range(Some((0, 1)), (0, 1), |i| live.contains(&i)));
    }

    #[test]
    fn settings_general_scroll_renders_all_bottom_strips() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let gfx = std::rc::Rc::new(Gfx::new().expect("gfx"));
        let st = State::new(
            lumo_core::config::Config::default(),
            lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None },
        );
        let ctx = Ctx { apps: 6, monitor: 1, w: 1920.0, h: 1080.0 };
        let w = What::Settings(crate::state::Page::General);
        let (pw, ph) = views::size(&st, &gfx.shared, ctx, &w);
        let mut body_area = rect(0.0, 0.0, pw, ph);
        let mut body_total = 0.0f32;
        let _ = gfx
            .offscreen(pw.ceil() as u32, ph.ceil() as u32, 1.0, |p| {
                let mut ui = Ui::new(p, &st, ctx);
                views::draw(&mut ui, &w);
                if let Some((a, t)) = ui.out.body {
                    body_area = a;
                    body_total = t;
                }
            })
            .expect("draw settings general");
        assert!(body_total > body_area.h, "Settings General should scroll: total={body_total} view={}", body_area.h);
        let root = gfx.compositor.CreateContainerVisual().unwrap();
        let lens = Lens::new(&gfx).expect("lens");
        let motion = Motion { reduced: true, ..Motion::default() };
        let cx = Cx { gfx: &gfx, st: &st, ctx, scale: 1.5, motion, lens: &lens };
        let mut body = Body::new(&cx, &root, body_area, body_total).expect("body");
        body.paint(&cx, &w, false).expect("initial paint");
        // Periodic tick (`again = true`) while scrolled at top must still keep lookahead strips.
        body.paint(&cx, &w, true).expect("again paint at top");
        let last = body.last_strip(cx.scale);
        if last <= 4 {
            assert_eq!(body.strips.len() as i32, last + 1, "all strips should stay resident when last <= 4");
        }
        // Jump all the way to the bottom and verify bottom rows ("App open and close animation", "Export") exist!
        body.go(&cx, &w, body.limit(), None).expect("scroll to bottom");
        let want = body.strip_range(cx.scale);
        assert!((want.0..=want.1).all(|i| body.strips.contains_key(&i)), "bottom strips missing: want={want:?}");
        let labels: Vec<String> = body.out.spots.iter().map(|s| s.label.clone()).collect();
        assert!(
            labels.iter().any(|l| l.contains("animation") || l.contains("Export") || l.contains("Backup")),
            "expected bottom Settings General controls to be live in merged strip_outs, got: {labels:?}"
        );
    }
}
