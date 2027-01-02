//! The mouse and the keyboard.
use crate::acts::At;
use crate::app::{App, Tick};
use crate::overlay::{Cargo, Panel, Side, Slot};
use crate::state::*;
use crate::surface::{Place, Poke};
use crate::ui::Role;
use crate::uia::Ask;
use crate::views::topic;
use crate::win::{self, Button, Ev};
use lumo_core::config::{Bar, Island};
use lumo_core::edit::{Move, TextBox};
use lumo_core::i18n::tr;
use lumo_core::layout::{drop_index, move_item};
use lumo_core::{rect, Rect};
use lumo_platform::{audio, clipboard, keys, taskbar, util, wins};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// What the held mouse button is doing. Screens are given by their input window.
pub enum Grab {
    None,
    /// Pressed on a place; it counts when released on the same one.
    Press {
        win: isize,
        slot: Slot,
        place: Place,
        label: String,
        button: Button,
        x: f32,
        y: f32,
        drag: Option<String>,
        take: Option<u64>,
        shelf_drag: Option<Option<u64>>,
    },
    /// The slider and its box, and whether it is one of the thick ones.
    Slide(Slide, Rect, bool),
    Text(Field, Slot),
    /// An app being moved along the bar.
    App(String, isize),
    /// An app tile being dragged inside Start menu (reorder, stack into group, or pull out of group).
    StartApp {
        slot: Slot,
        app_id: String,
        from_group: Option<String>,
    },
    /// A background tray app tile being dragged inside `What::Background` toward the Hidden drop zone.
    TrayApp {
        slot: Slot,
        key: String,
    },
    Island(Island),
    /// Solo floating Live Activity pill (`Side::Live`) being dragged to a top/bottom magnetic grid slot.
    LiveFloat,
    /// A window hanging on the pointer by its picture.
    Window,
    /// An open panel or menu being smoothly dragged by its header/empty chrome.
    Panel {
        win: isize,
        slot: Slot,
        start_x: f32,
        start_y: f32,
        orig: (f32, f32),
        moved: bool,
    },
    /// Active freehand/shape/blur/crop stroke inside `What::ShotEditor`'s `canvas_rect`.
    Annotate {
        win: isize,
        slot: Slot,
        canvas: Rect,
    },
}

/// Pointer travel that turns a click into a drag.
const APP_DRAG: f32 = 5.0;
const ISLAND_DRAG: f32 = 9.0;
const PANEL_DRAG: f32 = 4.0;
const TAKE_DRAG: f32 = 6.0;
/// A click on a preview may be a hurried one.
const WINDOW_DRAG: f32 = 14.0;
/// How far one notch of the wheel scrolls.
const NOTCH: f32 = 92.0;

impl App {
    fn index(&self, win: isize) -> Option<usize> {
        self.screens.iter().position(|s| s.input == win)
    }

    pub fn input(&mut self, e: Ev) {
        match e {
            Ev::Move(h, x, y) => self.moved(h, x, y),
            Ev::Leave(h) => {
                // Automatic checks only pretend to have a pointer, so Windows says it is not here.
                if matches!(self.grab, Grab::None) && !self.run.hands_off {
                    if let Some(n) = self.index(h) {
                        self.point(n, None);
                    }
                }
            }
            Ev::Press(h, b, x, y) => self.press(h, b, x, y),
            Ev::Release(h, b, x, y) => self.release(h, b, x, y),
            // Letting go ourselves also reports this, perhaps after the next press.
            Ev::Lost if !win::captured() => self.let_go(),
            Ev::Wheel(h, d, x, y) => self.wheel(h, d, x, y),
            Ev::HWheel(h, d, x, y) => self.hwheel(h, d, x, y),
            Ev::Key(k) => self.key_down(k),
            Ev::Char(c) => self.typed(c),
            Ev::Ime(ime) => self.ime(ime),
            _ => {}
        }
    }

    // The mouse.

    /// The pointer moved on screen `n`; if the bar is away, see whether it is being called.
    fn at_the_edge(&mut self, n: usize) {
        // What is full screen has the edge to itself: a video has buttons there, and in a game the
        // pointer goes anywhere without being seen.
        if self.screens[n].side == Side::Here || self.waiting(Tick::Reveal) || self.covered.contains(&self.screens[n].m.id) {
            return;
        }
        // While the bar is away, a panel in the middle of the screen hears the pointer too.
        if !self.at_edge(&self.screens[n]) {
            return;
        }
        self.after(Tick::Reveal, 30);
    }
    fn moved(&mut self, h: isize, sx: i32, sy: i32) {
        let Some(n) = self.index(h) else { return };
        let pos = (sx, sy);
        self.last = pos;
        if self.switch_cursor.is_some() && pointer_moved(&mut self.switch_cursor, pos) && matches!(self.hover, Some((_, Slot::Sheet, _))) {
            // Re-evaluate hover if a synthetic move already cached the spot under the still cursor.
            self.hover = None;
        }
        if matches!(self.grab, Grab::Window) {
            return self.haul();
        }
        self.at_the_edge(n);
        let (x, y) = self.screens[n].desktop_point(sx, sy);
        match &self.grab {
            Grab::None => {
                self.point(n, Some((x, y)));
                self.point_clip();
            }
            Grab::Press { slot, place, x: px, y: py, shelf_drag: Some(target), button: Button::Left, .. } => {
                if (x - px).hypot(y - py) > TAKE_DRAG {
                    let (target, slot, place, scale) = (*target, *slot, *place, self.screens[n].scale);
                    self.grab = Grab::None;
                    self.squeeze(n, slot, false);
                    self.feel(n, slot, place, None);
                    self.point(n, None);
                    self.take_out_shelf(target, scale);
                }
            }
            Grab::Press { slot, place, x: px, y: py, take: Some(id), button: Button::Left, .. } => {
                if (x - px).hypot(y - py) > TAKE_DRAG {
                    let (id, slot, place, scale) = (*id, *slot, *place, self.screens[n].scale);
                    self.grab = Grab::None;
                    self.squeeze(n, slot, false);
                    self.feel(n, slot, place, None);
                    self.point(n, None);
                    self.take_out(id, scale);
                }
            }
            Grab::Press { slot, place, x: px, y: py, drag, button, .. } => {
                let far = (x - px).hypot(y - py);
                if *button != Button::Left {
                    return;
                }
                match (slot, drag.clone()) {
                    (Slot::Bar(Island::Apps), Some(key)) if far > APP_DRAG && self.is_island(n, Slot::Bar(Island::Apps)) => {
                        let place = *place;
                        self.hide_tip();
                        self.feel(n, Slot::Bar(Island::Apps), place, None);
                        self.grab = Grab::App(key, h);
                        self.drag_app(n, x);
                    }
                    (s, Some(key)) if far > 6.0 && self.panel() == Some(&What::Start) && !self.is_island(n, *s) => {
                        let (slot, place) = (*s, *place);
                        self.hide_tip();
                        self.feel(n, slot, place, None);
                        let from_group = self.st.open_group.clone();
                        self.grab = Grab::StartApp { slot, app_id: key.clone(), from_group: from_group.clone() };
                        self.drag_start_app(n, slot, key, from_group, x, y);
                    }
                    (s, Some(key)) if far > 6.0 && self.panel() == Some(&What::Background) && !self.is_island(n, *s) => {
                        let (slot, place) = (*s, *place);
                        self.hide_tip();
                        self.feel(n, slot, place, None);
                        self.grab = Grab::TrayApp { slot, key: key.clone() };
                        self.drag_tray_app(n, slot, key, x, y);
                    }
                    (Slot::Bar(Island::Activity), None) if far > ISLAND_DRAG && self.shown.panel.is_none() && self.screens[n].side == Side::Live => {
                        let place = *place;
                        self.hide_tip();
                        self.squeeze(n, Slot::Bar(Island::Activity), false);
                        self.feel(n, Slot::Bar(Island::Activity), place, None);
                        self.grab = Grab::LiveFloat;
                        self.shown.live_drag = Some((x, y));
                        self.st.live_snap_preview = Some(crate::layout::nearest_live_pos(self.screens[n].ctx, x, y));
                        self.dirty |= topic::VIEW;
                    }
                    (Slot::Bar(i), None) if far > ISLAND_DRAG && self.shown.panel.is_none() => {
                        let i = *i;
                        let place = *place;
                        self.hide_tip();
                        self.squeeze(n, Slot::Bar(i), false);
                        self.feel(n, Slot::Bar(i), place, None);
                        self.grab = Grab::Island(i);
                        self.drag_island(n, i, x);
                    }
                    (Slot::Pop, None) if far > WINDOW_DRAG && matches!(self.panel(), Some(What::Windows(_))) => {
                        let (place, px, py) = (*place, *px, *py);
                        let Some((Act::Window(win), r)) = self.screens[n].spot(Slot::Pop, place).map(|(s, r)| (s.act.clone(), r)) else { return };
                        let home = self.screens[n].nest(&self.st).unwrap_or_default();
                        self.feel(n, Slot::Pop, place, None);
                        self.close(false);
                        self.point(n, None);
                        // An earlier press does not count.
                        util::pressed(VK_ESCAPE);
                        self.grab = Grab::Window;
                        self.shown.cargo = Some(Cargo { win, at: self.last, grip: (px - r.x, py - r.y), home, to: None });
                        self.haul();
                    }
                    _ => {}
                }
            }
            Grab::Slide(s, r, thick) => {
                let (s, r, thick) = (s.clone(), *r, *thick);
                self.slide(&s, r, thick, x, y);
            }
            Grab::Text(f, slot) => {
                let (f, slot) = (*f, *slot);
                self.place_caret(n, slot, f, x, true);
            }
            Grab::App(..) => self.drag_app(n, x),
            Grab::StartApp { slot, app_id, from_group, .. } => {
                let (slot, app_id, from_group) = (*slot, app_id.clone(), from_group.clone());
                self.drag_start_app(n, slot, app_id, from_group, x, y);
            }
            Grab::TrayApp { slot, key } => {
                let (slot, key) = (*slot, key.clone());
                self.drag_tray_app(n, slot, key, x, y);
            }
            Grab::Island(i) => {
                let i = *i;
                self.drag_island(n, i, x);
            }
            Grab::LiveFloat => {
                self.shown.live_drag = Some((x, y));
                self.st.live_snap_preview = Some(crate::layout::nearest_live_pos(self.screens[n].ctx, x, y));
                self.dirty |= topic::VIEW;
            }
            Grab::Panel { win, slot, start_x, start_y, orig, moved } => {
                if *win != h {
                    return;
                }
                let dx = x - *start_x;
                let dy = y - *start_y;
                if *moved || dx.hypot(dy) > PANEL_DRAG {
                    let next = (orig.0 + dx, orig.1 + dy);
                    let slot = *slot;
                    if let Grab::Panel { moved, .. } = &mut self.grab {
                        *moved = true;
                    }
                    self.shown.dragging_panel = true;
                    if slot == Slot::Menu {
                        if let Some(m) = &mut self.shown.menu {
                            m.offset = next;
                        }
                    } else if let Some(p) = &mut self.shown.panel {
                        p.offset = next;
                    }
                    self.dirty |= topic::VIEW;
                }
            }
            Grab::Annotate { win, slot, canvas } => {
                if *win != h || canvas.w <= 1.0 || canvas.h <= 1.0 {
                    return;
                }
                let (slot, canvas) = (*slot, *canvas);
                let local = self.screens[n].surface(slot).map(|s| (x - s.rect.x, y - s.rect.y)).unwrap_or((x, y));
                let nx = ((local.0 - canvas.x) / canvas.w).clamp(0.0, 1.0);
                let ny = ((local.1 - canvas.y) / canvas.h).clamp(0.0, 1.0);
                if self.st.editor.tool == lumo_core::annotate::AnnotationTool::Crop {
                    if let Some((start, _)) = self.st.editor.crop_drag {
                        self.st.editor.crop_drag = Some((start, (nx, ny)));
                        self.dirty |= topic::VIEW;
                    }
                } else if let Some(ref mut ann) = self.st.editor.active {
                    match &mut ann.kind {
                        lumo_core::annotate::AnnotationKind::Pen(pts) | lumo_core::annotate::AnnotationKind::Highlighter(pts) => {
                            if pts.last().is_none_or(|p| (p.0 - nx).hypot(p.1 - ny) > 0.002) {
                                pts.push((nx, ny));
                            }
                        }
                        lumo_core::annotate::AnnotationKind::Arrow { to, .. } => *to = (nx, ny),
                        lumo_core::annotate::AnnotationKind::Rect { b, .. } | lumo_core::annotate::AnnotationKind::Blur { b, .. } => *b = (nx, ny),
                        lumo_core::annotate::AnnotationKind::Text { .. } => {}
                    }
                    self.dirty |= topic::VIEW;
                }
            }
            Grab::Window => {}
        }
    }

    /// The window on the pointer follows it, and where it would go is marked.
    pub fn haul(&mut self) {
        let Some(mut c) = self.shown.cargo else { return };
        // The keyboard belongs to another program, so nobody tells us about its keys.
        self.later(Tick::Haul, 60);
        if util::pressed(VK_ESCAPE) || !wins::exists(c.win) {
            win::capture(None);
            return self.let_go();
        }
        c.at = self.last;
        let (x, y) = c.at;
        let glass = |s: &crate::overlay::Overlay| {
            let (x, y) = s.point(x - s.m.x, y - s.m.y);
            s.hit(&self.st, x, y).is_some()
        };
        let back = c.home.contains(x as f32, y as f32) || self.screens.iter().any(glass);
        c.to = if back { None } else { wins::landing(c.win, x, y) };
        self.shown.cargo = Some(c);
        if self.dirty == 0 {
            // Nothing else has changed, so there is no need to look at everything.
            self.aside();
            for s in &mut self.screens {
                if s.haul(&self.st, self.motion, Some(&c), 0).is_err() {
                    self.dirty |= topic::VIEW;
                }
            }
        }
    }
    fn drop_window(&mut self) {
        self.dirty |= topic::VIEW;
        let Some((win, to)) = self.shown.cargo.take().and_then(|c| Some((c.win, c.to?))) else { return };
        if wins::move_to(win, &to) {
            if !self.run.hands_off {
                wins::front(win);
            }
            self.after(Tick::Windows, 200);
        } else {
            self.say(tr("This window stays where it is"), tr("It runs as administrator, so Windows does not let others move it."));
        }
    }

    /// The pointer is at a point of screen `n`, or has left it.
    pub fn point(&mut self, n: usize, at: Option<(f32, f32)>) {
        let win = self.screens[n].input;
        let hit = at.and_then(|(x, y)| self.screens[n].hit(&self.st, x, y)).filter(|(s, _)| self.shown.menu.is_none() || *s == Slot::Menu).map(|(s, p)| (win, s, p));
        self.pointer = at.map(|(x, y)| (win, x, y));
        let over_apps = matches!(hit, Some((_, Slot::Bar(Island::Apps), _)));
        let spot_act = hit.and_then(|(_, s, p)| self.screens[n].spot(s, p?)).map(|(s, _)| s.act.clone());
        // Card-wide Home Timer / To-do hover runs BEFORE `hit == self.hover` early-return so moving
        // across non-spot padding inside either card expands it smoothly without crossing a Spot!
        self.update_home_hover(n, hit, at, spot_act.as_ref());
        if hit == self.hover {
            if let (true, Some((x, _))) = (over_apps, at) {
                self.screens[n].lens_to(x, self.motion);
            }
            return;
        }
        let was = std::mem::replace(&mut self.hover, hit);
        // Pause toast countdown & expiration while the pointer hovers over the notification toast.
        let over_toast = matches!(hit, Some((_, Slot::Toast, _)))
            || (self.st.cfg.alerts.anchor == lumo_core::config::NotifyAnchor::InPill
                && matches!(hit, Some((_, Slot::Bar(Island::Pill), _)))
                && self.shown.panel.is_none());
        let now = Instant::now();
        if let Some(t) = &mut self.st.toast {
            let changed = if over_toast { t.pause(now) } else { t.resume(now) };
            if changed {
                self.dirty |= topic::PILL | topic::NOTES;
            }
        }
        // Another surface than before: that one loses its highlight.
        if let Some((w, slot, _)) = was.filter(|w| hit.is_none_or(|h| (h.0, h.1) != (w.0, w.1))) {
            if let Some(k) = self.index(w) {
                let _ = self.screens[k].with(&self.st, self.motion, slot, |cx, s| s.page.hover(cx, None));
                if let Slot::Bar(i) = slot {
                    self.screens[k].lift(&self.st, i, false, self.motion);
                }
                if slot == Slot::Bar(Island::Apps) {
                    self.screens[k].magnify(None, self.motion);
                }
            }
        }
        if let Some((_, slot, place)) = hit {
            let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| s.page.hover(cx, place));
            if let (Slot::Bar(i), true) = (slot, was.is_none_or(|w| (w.0, w.1) != (win, slot))) {
                self.screens[n].lift(&self.st, i, true, self.motion);
            }
            if over_apps && !matches!(was, Some((w, Slot::Bar(Island::Apps), _)) if w == win) {
                self.screens[n].magnify(at.map(|a| a.0), self.motion);
            }
        }
        let spot = hit.and_then(|(_, s, p)| self.screens[n].spot(s, p?)).map(|(s, _)| s.clone());
        win::text_cursor(spot.as_ref().is_some_and(|s| s.role == Role::Field));
        // Pointing chooses in the switcher only after the cursor has moved.
        if let (Some(What::Switcher), Some(Act::Window(w))) = (self.panel(), spot.as_ref().map(|s| &s.act)) {
            if self.switch_cursor.is_none() {
                if let Some(i) = self.st.switch.iter().position(|x| x == w).filter(|i| *i != self.st.selected) {
                    self.st.selected = i;
                    self.dirty |= topic::VIEW;
                }
            }
        }
        self.previews(hit, spot.map(|s| (s.act, s.tip)));
    }

    /// Flicker-free Home Timer <-> To-do card-wide hover split:
    /// - Hovering ANYWHERE inside `home_timer_rect` or `home_todo_rect` (including card padding)
    ///   smoothly expands that card (`50% -> 61%`).
    /// - Runs on every pointer move (even when `hit == self.hover`) and only dirties state on transitions.
    /// - Leaving both cards schedules a gentle `160 ms` leave hysteresis (`Tick::HomeLeave`).
    fn update_home_hover(&mut self, n: usize, hit: Option<(isize, Slot, Option<Place>)>, at: Option<(f32, f32)>, spot_act: Option<&Act>) {
        if self.panel() != Some(&What::Home) || self.shown.menu.is_some() {
            return;
        }
        let home_slot = hit.and_then(|(_, s, _)| matches!(s, Slot::Pop | Slot::Bar(_)).then_some(s));
        if self.st.field == Some(Field::Todo) {
            self.cancel(Tick::HomeLeave);
            if self.st.home_focus != HomeFocus::Todo {
                self.st.home_focus = HomeFocus::Todo;
                self.st.timer_expanded = false;
                self.dirty |= topic::VIEW | topic::TIMER;
            }
            self.set_home_split(Self::home_split_target(HomeFocus::Todo));
        } else if self.st.timer_presets_open {
            self.cancel(Tick::HomeLeave);
            if self.st.home_focus != HomeFocus::Timer || !self.st.timer_expanded {
                self.st.home_focus = HomeFocus::Timer;
                self.st.timer_expanded = true;
                self.dirty |= topic::VIEW | topic::TIMER;
            }
            self.set_home_split(Self::home_split_target(HomeFocus::Timer));
        } else if let (Some(slot), Some((px, py))) = (home_slot, at) {
            let local = self.screens[n].surface(slot).and_then(|s| s.local(px, py));
            let timer_hit = local.is_some_and(|(lx, ly)| self.st.home_timer_rect.borrow().is_some_and(|r| r.contains(lx, ly)));
            let todo_hit = local.is_some_and(|(lx, ly)| self.st.home_todo_rect.borrow().is_some_and(|r| r.contains(lx, ly)));
            let target_focus = if timer_hit {
                Some(HomeFocus::Timer)
            } else if todo_hit {
                Some(HomeFocus::Todo)
            } else {
                match spot_act {
                    Some(Act::HomeFocus(f)) => Some(*f),
                    Some(
                        Act::ToggleTimerPresets
                        | Act::TimerPreset(_)
                        | Act::TimerAdjust(_)
                        | Act::Focus
                        | Act::TimerPause
                        | Act::TimerStop
                        | Act::TimerCancel
                        | Act::TimerReset
                        | Act::Timer(_),
                    ) => Some(HomeFocus::Timer),
                    Some(Act::Field(Field::Todo) | Act::TodoDone(_) | Act::TodoDelete(_)) => Some(HomeFocus::Todo),
                    _ => None,
                }
            };
            match target_focus {
                Some(f) if f != HomeFocus::None => {
                    self.cancel(Tick::HomeLeave);
                    if self.st.home_focus != f || self.st.timer_expanded != (f == HomeFocus::Timer) {
                        self.st.home_focus = f;
                        self.st.timer_expanded = f == HomeFocus::Timer;
                        self.dirty |= topic::VIEW | topic::TIMER;
                    }
                    self.set_home_split(Self::home_split_target(f));
                }
                _ => {
                    if self.st.home_focus != HomeFocus::None {
                        self.after(Tick::HomeLeave, 160);
                    }
                }
            }
        } else if self.st.home_focus != HomeFocus::None {
            self.after(Tick::HomeLeave, 160);
        }
    }

    /// Tooltips, and pictures of an app's windows when pointing at it.
    fn previews(&mut self, hit: Option<(isize, Slot, Option<Place>)>, spot: Option<(Act, Option<String>)>) {
        self.hide_tip();
        // Whoever has just called the bar is still looking for something, not pointing at it.
        let calling = self.revealed.is_some() && self.screens.iter().any(|s| self.at_edge(s));
        let rest = if calling { 1000 } else { 450 };
        let windows = match &spot {
            Some((Act::App(id), _)) if matches!(hit, Some((_, Slot::Bar(_), _))) => self.st.tasks.iter().find(|t| t.id == *id).filter(|t| !t.windows.is_empty()).map(|t| t.id.clone()),
            _ => None,
        };
        if self.soft {
            let over_it = matches!(hit, Some((_, s, _)) if s == Slot::Pop || matches!(s, Slot::Bar(i) if self.panel().and_then(|w| crate::overlay::panel_owner(&self.st, w)) == Some(i)));
            match (&windows, self.panel()) {
                (Some(a), Some(What::Windows(b))) if a == b => self.cancel(Tick::Unhover),
                // From one app to the next without waiting.
                (Some(_), Some(What::Windows(_))) => {
                    self.cancel(Tick::Unhover);
                    self.after(Tick::Tip, 60);
                }
                _ if over_it => self.cancel(Tick::Unhover),
                _ => self.after(Tick::Unhover, 260),
            }
            if windows.is_none() && spot.as_ref().is_some_and(|s| s.1.is_some()) {
                self.after(Tick::Tip, rest);
            }
        } else if self.shown.panel.is_none() && matches!(spot, Some((Act::Open(What::Shot), _))) {
            // Long enough for a pointer that only passes by.
            self.after(Tick::Tip, 140);
        } else if windows.is_some() && self.shown.panel.is_none() || windows.is_none() && spot.is_some_and(|s| s.1.is_some()) {
            self.after(Tick::Tip, rest);
        }
    }
    fn hide_tip(&mut self) {
        self.cancel(Tick::Tip);
        if self.shown.tip.take().is_some() {
            self.dirty |= topic::VIEW;
        }
    }
    /// The pointer has rested on something long enough.
    pub fn show_tip(&mut self) {
        let Some((win, slot, Some(place))) = self.hover else { return };
        let Some(n) = self.index(win) else { return };
        if !matches!(self.grab, Grab::None) || self.shown.menu.is_some() {
            return;
        }
        let Some((s, r)) = self.screens[n].spot(slot, place).map(|(s, r)| (s.clone(), r)) else { return };
        let mon = self.screens[n].m.id;
        if let (Act::App(id), Slot::Bar(_)) = (&s.act, slot) {
            if self.st.tasks.iter().any(|t| t.id == *id && !t.windows.is_empty()) {
                if self.soft || self.shown.panel.is_none() {
                    self.open_soft(What::Windows(id.clone()), mon, r);
                }
                return;
            }
        }
        if matches!(s.act, Act::Open(What::Shot)) && self.shown.panel.is_none() {
            return self.open_soft(What::Shot, mon, r);
        }
        if let Some(t) = s.tip.filter(|t| !t.is_empty()) {
            if self.soft {
                self.close(false);
            }
            self.shown.tip = Some(Panel { what: What::Tip(t), monitor: mon, from: r, offset: (0.0, 0.0) });
            self.dirty |= topic::VIEW;
        }
    }

    fn press(&mut self, h: isize, button: Button, sx: i32, sy: i32) {
        let Some(n) = self.index(h) else { return };
        if self.st.voice_ptt_capturing {
            let vk = match button {
                Button::Middle => Some(0x04_u32),
                Button::X1 => Some(0x05_u32),
                Button::X2 => Some(0x06_u32),
                _ => None,
            };
            if let Some(vk) = vk {
                self.st.voice_ptt_capturing = false;
                self.st.cfg.voice.ptt_vk = vk;
                self.push_voice_live();
                self.save_voice_debounced();
                self.dirty |= topic::VIEW;
                return;
            }
        }
        if matches!(button, Button::X1 | Button::X2) {
            return;
        }
        if matches!(self.grab, Grab::Window) {
            // Any other button means "never mind".
            win::capture(None);
            return self.let_go();
        }
        let (x, y) = self.screens[n].desktop_point(sx, sy);
        self.point(n, Some((x, y)));
        self.hide_tip();
        self.show_focus(None);
        let hit = self.screens[n].hit(&self.st, x, y);
        if self.shown.menu.is_some() && !matches!(hit, Some((Slot::Menu, _))) {
            self.close_menu();
            // The menu was in the way of whatever is under it: this click only closed it.
            return;
        }
        let Some((slot, place)) = hit else {
            // Clicking outside any open floating window/sheet/popover closes it cleanly
            // (except Task Manager when pinned Always on top).
            if self.shown.panel.is_some()
                && !matches!(self.panel(), Some(What::Tasks) if self.st.tasks_mgr.always_on_top)
            {
                self.close(false);
            }
            return;
        };
        let Some((spot, r)) = place.and_then(|p| self.screens[n].spot(slot, p)).map(|(s, r)| (s.clone(), r)) else {
            // Inside `What::ShotEditor`'s canvas viewport: begin annotation stroke / crop / text placement.
            if button == Button::Left && self.panel() == Some(&What::ShotEditor) && slot == Slot::Sheet {
                let canvas = self.st.editor.canvas_rect.get();
                let local = self.screens[n].surface(slot).map(|s| (x - s.rect.x, y - s.rect.y)).unwrap_or((x, y));
                if canvas.w > 1.0 && canvas.h > 1.0 && canvas.contains(local.0, local.1) {
                    if wins::foreground() != h {
                        self.keep_open(h);
                    }
                    let nx = ((local.0 - canvas.x) / canvas.w).clamp(0.0, 1.0);
                    let ny = ((local.1 - canvas.y) / canvas.h).clamp(0.0, 1.0);
                    let tool = self.st.editor.tool;
                    if tool == lumo_core::annotate::AnnotationTool::Text {
                        if self.st.editor.text_at.is_some() {
                            self.commit_editor_text();
                        }
                        self.st.editor.text_at = Some((nx, ny));
                        self.st.drafts.insert(Field::EditorText, TextBox::default());
                        self.set_field(Some(Field::EditorText));
                        self.dirty |= topic::VIEW | topic::EDIT;
                        return;
                    }
                    if self.st.editor.text_at.is_some() {
                        self.commit_editor_text();
                    }
                    if tool == lumo_core::annotate::AnnotationTool::Crop {
                        self.st.editor.crop_drag = Some(((nx, ny), (nx, ny)));
                        self.st.editor.active = None;
                    } else {
                        let kind = match tool {
                            lumo_core::annotate::AnnotationTool::Pen => lumo_core::annotate::AnnotationKind::Pen(vec![(nx, ny)]),
                            lumo_core::annotate::AnnotationTool::Highlighter => lumo_core::annotate::AnnotationKind::Highlighter(vec![(nx, ny)]),
                            lumo_core::annotate::AnnotationTool::Arrow => lumo_core::annotate::AnnotationKind::Arrow { from: (nx, ny), to: (nx, ny) },
                            lumo_core::annotate::AnnotationTool::Rect => lumo_core::annotate::AnnotationKind::Rect { a: (nx, ny), b: (nx, ny) },
                            lumo_core::annotate::AnnotationTool::Blur => lumo_core::annotate::AnnotationKind::Blur { a: (nx, ny), b: (nx, ny) },
                            lumo_core::annotate::AnnotationTool::Text | lumo_core::annotate::AnnotationTool::Crop => unreachable!(),
                        };
                        self.st.editor.active = Some(lumo_core::annotate::Annotation {
                            kind,
                            color: self.st.editor.color,
                            thickness: self.st.editor.thickness,
                        });
                    }
                    win::capture(Some(h));
                    self.grab = Grab::Annotate { win: h, slot, canvas };
                    self.dirty |= topic::VIEW;
                    return;
                }
            }
            // On an empty part of a bar island, left-click or right-click morphs the bar menu cleanly.
            if self.is_island(n, slot) && matches!(button, Button::Right | Button::Left) {
                self.open_menu(What::Menu(Menu::Bar), self.screens[n].m.id, x, y);
            } else if button == Button::Left && slot != Slot::Toast {
                // Any open panel or menu can be dragged smoothly by its header or empty chrome.
                let orig = if slot == Slot::Menu {
                    self.shown.menu.as_ref().map_or((0.0, 0.0), |m| m.offset)
                } else {
                    self.shown.panel.as_ref().map_or((0.0, 0.0), |p| p.offset)
                };
                win::capture(Some(h));
                self.grab = Grab::Panel { win: h, slot, start_x: x, start_y: y, orig, moved: false };
            } else {
                self.set_field(self.home_field());
            }
            return;
        };
        let place = place.unwrap();
        // A tray right-click hands focus over on release, after the click is confirmed.
        if button != Button::Right || !matches!(spot.alt, Act::TrayMenu(_)) {
            self.resume_tray_input(h);
        }
        // Using a panel that opened by itself makes it stay, and gives it the keyboard.
        if self.soft && button == Button::Left && matches!(spot.act, Act::Field(_)) {
            self.keep_open(h);
        }
        // Back from another window to one of ours that stayed open, or clicking ANY editable field
        // on a Popover or Sheet: immediately claim focus!
        if ((slot == Slot::Sheet && matches!(self.panel(), Some(What::Settings(_) | What::Welcome(_) | What::Uninstall)))
            || (button == Button::Left
                && matches!(slot, Slot::Toast | Slot::Pop | Slot::Bar(_))
                && matches!(spot.act, Act::Field(_))))
            && wins::foreground() != h
        {
            self.keep_open(h);
        }
        win::capture(Some(h));
        self.grab = match (&spot.act, button) {
            (Act::Slide(s), Button::Left) => {
                let thick = spot.r.h > 26.0 && spot.r.w > spot.r.h * 2.2;
                self.slide(s, r, thick, x, y);
                Grab::Slide(s.clone(), r, thick)
            }
            (Act::Field(f), Button::Left) => {
                self.set_field(Some(*f));
                self.place_caret(n, slot, *f, x, win::held(VK_SHIFT));
                Grab::Text(*f, slot)
            }
            _ => {
                if button == Button::Left && matches!(slot, Slot::Bar(_)) {
                    self.squeeze(n, slot, true);
                }
                self.feel(n, slot, place, Some((x, y)));
                let shelf_drag = match &spot.act {
                    Act::ShelfDragItem(id) => Some(Some(*id)),
                    Act::ShelfDragAll => Some(None),
                    _ => None,
                };
                Grab::Press { win: h, slot, place, label: spot.label.clone(), button, x, y, drag: spot.drag.clone(), take: spot.take, shelf_drag }
            }
        };
    }
    /// What was pressed gives way and lights up at that point; `None` when it is let go.
    fn feel(&mut self, n: usize, slot: Slot, place: Place, at: Option<(f32, f32)>) {
        let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| {
            s.page.press(cx, place, at.map(|(x, y)| (x - s.rect.x, y - s.rect.y)))?;
            match s.page.spot(place).and_then(|p| p.pic.as_ref()) {
                Some(key) => s.page.poke(cx, key, if at.is_some() { Poke::Down } else { Poke::Up }),
                None => Ok(()),
            }
        });
    }
    /// A panel that has grown out of an island takes its place, but is not the bar.
    fn is_island(&self, n: usize, slot: Slot) -> bool {
        matches!(slot, Slot::Bar(_)) && matches!(self.screens[n].surface(slot).map(|s| &s.what), Some(What::Island(_)))
    }
    /// The glass gives way a little under the finger.
    fn squeeze(&mut self, n: usize, slot: Slot, down: bool) {
        let on = if down { self.motion.feedback() } else { self.motion.bounce() };
        let island = matches!(self.screens[n].surface(slot).map(|s| &s.what), Some(What::Island(i)) if *i != Island::Apps);
        let venom = self.st.cfg.bar.venom;
        // Letting go always counts, whatever the island has become since.
        if !down || island && !self.motion.reduced {
            let _ = self.screens[n].with(&self.st, self.motion, slot, |_, s| s.glass.press_fluid(down, on, venom));
        }
    }

    fn release(&mut self, h: isize, button: Button, sx: i32, sy: i32) {
        let Some(n) = self.index(h) else { return };
        if matches!(self.grab, Grab::Window) {
            self.moved(h, sx, sy);
        }
        let (x, y) = self.screens[n].desktop_point(sx, sy);
        let monitor = self.screens[n].m.id;
        let grab = std::mem::replace(&mut self.grab, Grab::None);
        win::capture(None);
        match grab {
            Grab::Press { win, slot, place, label, button: b, .. } if win == h && b == button => {
                self.squeeze(n, slot, false);
                self.feel(n, slot, place, None);
                let hit = self.screens[n].hit(&self.st, x, y);
                let Some((spot, from)) = self.screens[n].spot(slot, place).map(|(s, r)| (s.clone(), r)) else { return };
                // The page may have changed in the meantime; then this is a different button.
                if hit != Some((slot, Some(place))) || spot.label != label {
                    return;
                }
                let at = At { monitor, slot, from, x, y };
                match button {
                    Button::Left => self.act(spot.act, at),
                    Button::Right => {
                        // The menu is about this one, so the card next to the results should be too.
                        if let Act::Result(i) | Act::SearchSelect(i) = spot.act {
                            self.st.selected = i;
                            self.st.search_selected = i;
                            self.dirty |= topic::SEARCH;
                        }
                        let act = match (&spot.alt, slot) {
                            (Act::None, _) if self.is_island(n, slot) => Act::Open(What::Menu(Menu::Bar)),
                            (Act::TrayMenu(i), _) if win::held(VK_SHIFT) => Act::TrayNativeMenu(*i),
                            _ => spot.alt,
                        };
                        self.act(act, at);
                    }
                    Button::Middle => match spot.act {
                        Act::App(id) if slot == Slot::Bar(Island::Apps) && self.st.cfg.bar.middle_click_closes => self.act(Act::CloseApp(id), at),
                        Act::App(id) => self.act(Act::NewWindow(id), at),
                        Act::Window(w) => self.act(Act::CloseWindow(w), at),
                        _ => {}
                    },
                    Button::X1 | Button::X2 => {}
                }
            }
            Grab::Press { slot, place, .. } => {
                self.squeeze(n, slot, false);
                self.feel(n, slot, place, None);
            }
            Grab::Slide(s, ..) => self.slide_end(&s),
            Grab::App(id, _) => self.drop_app(n, &id),
            Grab::StartApp { .. } => self.drop_start_app(monitor),
            Grab::TrayApp { key, .. } => {
                let over = self.st.tray_drag_over_hidden;
                self.st.tray_drag_key = None;
                self.st.tray_drag_over_hidden = false;
                if over {
                    let at = At { monitor, slot: Slot::Pop, from: Rect::default(), x, y };
                    self.act(Act::TrayToggleHide(key), at);
                } else {
                    self.dirty |= topic::VIEW;
                }
            }
            Grab::Island(i) => {
                self.shown.held = None;
                let h = self.screens[n].ctx.h;
                let cur_edge = self.st.cfg.bar.edge_for(i);
                if cur_edge == lumo_core::config::Edge::Bottom && y < h * 0.30 {
                    let at = At { monitor, slot: Slot::Bar(i), from: Rect::default(), x, y };
                    self.act(Act::SetIslandEdge(i, lumo_core::config::FloatEdge::Top), at);
                } else if cur_edge == lumo_core::config::Edge::Top && y > h * 0.70 {
                    let at = At { monitor, slot: Slot::Bar(i), from: Rect::default(), x, y };
                    self.act(Act::SetIslandEdge(i, lumo_core::config::FloatEdge::Bottom), at);
                } else {
                    self.dirty |= topic::VIEW;
                }
            }
            Grab::LiveFloat => {
                self.shown.live_drag = None;
                let snap = self.st.live_snap_preview.take().unwrap_or_else(|| crate::layout::nearest_live_pos(self.screens[n].ctx, x, y));
                self.set(|c| c.bar.live_pos = snap);
            }
            Grab::Panel { moved, .. } => {
                self.shown.dragging_panel = false;
                if !moved {
                    self.set_field(self.home_field());
                } else {
                    self.dirty |= topic::VIEW;
                }
            }
            Grab::Annotate { .. } => {
                if let Some((a, b)) = self.st.editor.crop_drag.take() {
                    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
                    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
                    if x1 - x0 > 0.02 && y1 - y0 > 0.02 {
                        self.st.editor.doc.crop = Some((x0, y0, x1, y1));
                    }
                } else if let Some(ann) = self.st.editor.active.take() {
                    let keep = match &ann.kind {
                        lumo_core::annotate::AnnotationKind::Pen(pts) | lumo_core::annotate::AnnotationKind::Highlighter(pts) => !pts.is_empty(),
                        lumo_core::annotate::AnnotationKind::Arrow { from, to } => (from.0 - to.0).hypot(from.1 - to.1) > 0.004,
                        lumo_core::annotate::AnnotationKind::Rect { a, b } | lumo_core::annotate::AnnotationKind::Blur { a, b } => {
                            (b.0 - a.0).abs() > 0.004 && (b.1 - a.1).abs() > 0.004
                        }
                        lumo_core::annotate::AnnotationKind::Text { text, .. } => !text.is_empty(),
                    };
                    if keep {
                        self.st.editor.doc.push(ann);
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Grab::Window => self.drop_window(),
            _ => {}
        }
        // What was pressed may have taken the bar off this screen.
        if let Some(n) = self.screens.iter().position(|s| s.m.id == monitor) {
            self.point(n, Some((x, y)));
        }
    }
    /// The button was released where we could not see it.
    pub fn let_go(&mut self) {
        match std::mem::replace(&mut self.grab, Grab::None) {
            Grab::None => {}
            Grab::Press { win, slot, place, .. } => {
                if let Some(n) = self.index(win) {
                    self.squeeze(n, slot, false);
                    self.feel(n, slot, place, None);
                }
            }
            Grab::Slide(s, ..) => self.slide_end(&s),
            Grab::App(id, win) => {
                if let Some(n) = self.index(win) {
                    self.drop_app(n, &id);
                }
            }
            Grab::StartApp { .. } => {
                self.st.start_drag = None;
                self.dirty |= topic::VIEW;
            }
            Grab::TrayApp { .. } => {
                self.st.tray_drag_key = None;
                self.st.tray_drag_over_hidden = false;
                self.dirty |= topic::VIEW;
            }
            Grab::Island(..) => {
                self.shown.held = None;
                self.dirty |= topic::VIEW;
            }
            Grab::LiveFloat => {
                self.shown.live_drag = None;
                self.st.live_snap_preview = None;
                self.dirty |= topic::VIEW;
            }
            Grab::Annotate { .. } => {
                self.st.editor.active = None;
                self.st.editor.crop_drag = None;
                self.dirty |= topic::VIEW;
            }
            Grab::Panel { .. } => {
                self.shown.dragging_panel = false;
                self.dirty |= topic::VIEW;
            }
            Grab::Window => {
                self.shown.cargo = None;
                self.dirty |= topic::VIEW;
            }
            Grab::Text(..) => {}
        }
    }

    fn slide(&mut self, s: &Slide, r: Rect, thick: bool, x: f32, y: f32) {
        if matches!(s, Slide::VoiceTonePad) {
            let pad = 8.0_f32.min(r.w * 0.15).min(r.h * 0.15);
            let nx = ((x - (r.x + pad)) / (r.w - 2.0 * pad).max(1.0)).clamp(0.0, 1.0);
            let ny = 1.0 - ((y - (r.y + pad)) / (r.h - 2.0 * pad).max(1.0)).clamp(0.0, 1.0);
            let tx = (nx * 2.0 - 1.0).clamp(-1.0, 1.0);
            let ty = ny.clamp(0.0, 1.0);
            self.edit_voice_dsp(|d| {
                d.tone_x = tx;
                d.tone_y = ty;
            });
            return;
        }
        // Support both vertical fader sliders (e.g. Voice Mixer mic fader: UP = 1.0, DOWN = 0.0)
        // and horizontal sliders seamlessly based on the spot's own rect aspect ratio!
        let v = if r.h > r.w * 1.35 {
            let pad = (r.w * 0.5).min(r.h * 0.25);
            let span = (r.h - 2.0 * pad).max(1.0);
            1.0 - ((y - r.y - pad) / span)
        } else if thick {
            (x - r.x - r.h / 2.0) / (r.w - r.h).max(1.0)
        } else {
            (x - r.x) / r.w.max(1.0)
        };
        self.slide_to(s, v.clamp(0.0, 1.0));
    }
    pub fn slide_to(&mut self, s: &Slide, v: f32) {
        match s {
            Slide::Volume => {
                if self.st.sound.muted && v > 0.0 {
                    let _ = self.to.audio.send(audio::Cmd::ToggleMute);
                }
                (self.st.sound.volume, self.st.sound.muted) = (v, false);
                let _ = self.to.audio.send(audio::Cmd::Volume(v));
                self.dirty |= topic::SOUND;
            }
            Slide::App(exe) => {
                for x in self.st.sound.sessions.iter_mut().filter(|x| x.exe == *exe) {
                    x.volume = v;
                }
                let _ = self.to.audio.send(audio::Cmd::Session(exe.clone(), v));
                self.dirty |= topic::SOUND;
            }
            Slide::Brightness(m) => {
                for x in self.st.screens.iter_mut().filter(|x| x.monitor == *m) {
                    x.level = v;
                }
                lumo_platform::power::set_brightness(*m, v);
                self.brightness_shown(v);
            }
            Slide::Seek => {
                if let Some(t) = &mut self.st.track {
                    (t.position, t.at) = (t.duration * v as f64, Instant::now());
                    self.dirty |= topic::MEDIA;
                }
            }
            Slide::Tint => self.set(|c| c.look.tint = 0.3 + 0.65 * v),
            Slide::BarHeight => self.set(|c| c.bar.height = (Bar::HEIGHT_MIN + (Bar::HEIGHT_MAX - Bar::HEIGHT_MIN) * v).round()),
            Slide::BarGap => self.set(|c| c.bar.gap = (Bar::GAP_MIN + (Bar::GAP_MAX - Bar::GAP_MIN) * v).round()),
            Slide::IconSize => self.set(|c| c.bar.icon_size = (Bar::ICON_SIZE_MIN + (Bar::ICON_SIZE_MAX - Bar::ICON_SIZE_MIN) * v).round()),
            Slide::Magnify => self.set(|c| c.bar.magnify_scale = ((Bar::MAGNIFY_MIN + (Bar::MAGNIFY_MAX - Bar::MAGNIFY_MIN) * v) * 50.0).round() / 50.0),
            Slide::VoiceInputGain => {
                let lin = (v * 2.0).clamp(0.0, 2.0);
                self.st.cfg.voice.input_gain_db = if lin <= 1e-4 { -24.0 } else { (20.0 * lin.log10()).clamp(-24.0, 18.0) };
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Slide::VoiceInputGainDb => {
                self.st.cfg.voice.input_gain_db = (-24.0 + v * 42.0).clamp(-24.0, 18.0);
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Slide::VoiceMicPan => {
                self.st.cfg.voice.mic_pan = (-1.0 + v * 2.0).clamp(-1.0, 1.0);
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Slide::VoiceMonitorGain => {
                self.st.cfg.voice.monitor_gain = (v * 2.0).clamp(0.0, 2.0);
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Slide::VoiceRoutedAppGain => {
                self.st.cfg.voice.routed_app_gain = (v * 1.5).clamp(0.0, 1.5);
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Slide::VoiceGateThresh => self.edit_voice_dsp(|d| d.gate_threshold_db = -80.0 + v * 70.0),
            Slide::VoiceDenoise => self.edit_voice_dsp(|d| d.denoise_strength = v),
            Slide::VoiceDeesser => self.edit_voice_dsp(|d| d.deesser_amount = v),
            Slide::VoiceCompThresh => self.edit_voice_dsp(|d| d.compressor_threshold_db = -40.0 + v * 40.0),
            Slide::VoiceCompRatio => self.edit_voice_dsp(|d| d.compressor_ratio = 1.0 + v * 11.0),
            Slide::VoiceCompMakeup => self.edit_voice_dsp(|d| d.compressor_makeup_db = v * 18.0),
            Slide::VoiceEqLow => self.edit_voice_dsp(|d| d.eq_low_db = -12.0 + v * 24.0),
            Slide::VoiceEqMid => self.edit_voice_dsp(|d| d.eq_mid_db = -12.0 + v * 24.0),
            Slide::VoiceEqHigh => self.edit_voice_dsp(|d| d.eq_high_db = -12.0 + v * 24.0),
            Slide::VoiceToneWarmth => self.edit_voice_dsp(|d| d.voice_tone_warmth = -1.0 + v * 2.0),
            Slide::VoiceTonePresence => self.edit_voice_dsp(|d| d.voice_tone_presence = v),
            Slide::VoiceAirHarmonics => self.edit_voice_dsp(|d| d.air_exciter_harmonics = v),
            Slide::VoiceAirRangeKhz => self.edit_voice_dsp(|d| d.air_exciter_range_khz = 2.0 + v * 10.0),
            Slide::VoiceAirMix => self.edit_voice_dsp(|d| d.air_exciter_mix = v),
            Slide::VoiceSubDepth => self.edit_voice_dsp(|d| d.sub_bass_depth = v),
            Slide::VoiceSubFreqHz => self.edit_voice_dsp(|d| d.sub_bass_freq_hz = 40.0 + v * 120.0),
            Slide::VoiceSubMix => self.edit_voice_dsp(|d| d.sub_bass_mix = v),
            Slide::VoicePingTimeMs => self.edit_voice_dsp(|d| d.ping_pong_time_ms = 60.0 + v * 740.0),
            Slide::VoicePingFeedback => self.edit_voice_dsp(|d| d.ping_pong_feedback = v * 0.92),
            Slide::VoicePingMix => self.edit_voice_dsp(|d| d.ping_pong_mix = v),
            Slide::VoiceFxMix => self.edit_voice_dsp(|d| d.fx_mix = v),
            Slide::VoicePitch => self.edit_voice_dsp(|d| {
                let s = -40.0 + v * 80.0;
                d.fun_fx.pitch_semitones = s;
                d.pitch_semitones = 0.0;
            }),
            Slide::VoiceTonePad => {}
            Slide::VoiceGateHoldMs => self.edit_voice_dsp(|d| d.gate_hold_ms = 5.0 + v * 395.0),
            Slide::VoiceGateReleaseMs => self.edit_voice_dsp(|d| d.gate_release_ms = 20.0 + v * 580.0),
            Slide::VoiceAiNoiseStrength => self.edit_voice_dsp(|d| {
                d.ai_noise_strength = v;
                d.denoise_strength = v;
            }),
            Slide::VoiceEarDestroyerAmt => self.edit_voice_dsp(|d| d.fun_fx.ear_destroyer_amt = v),
            Slide::VoiceAutotuneSpeed => self.edit_voice_dsp(|d| d.fun_fx.autotune_speed = v),
            Slide::VoiceRobotFreq => self.edit_voice_dsp(|d| d.fun_fx.robot_freq = 60.0 + v * 340.0),
            Slide::VoiceRobotMix => self.edit_voice_dsp(|d| d.fun_fx.robot_mix = v),
            Slide::VoiceMegaphoneDrive => self.edit_voice_dsp(|d| d.fun_fx.megaphone_drive = v),
            Slide::VoiceReverbSize => self.edit_voice_dsp(|d| d.fun_fx.reverb_size = v),
            Slide::VoiceReverbMix => self.edit_voice_dsp(|d| d.fun_fx.reverb_mix = v),
            Slide::VoiceBitcrushAmt => self.edit_voice_dsp(|d| d.fun_fx.bitcrush_amt = v),
            Slide::VoiceChopperRate => self.edit_voice_dsp(|d| d.fun_fx.chopper_rate = 2.0 + v * 30.0),
            Slide::VoiceChopperDepth => self.edit_voice_dsp(|d| d.fun_fx.chopper_depth = v),
            Slide::VoiceChorusDepth => self.edit_voice_dsp(|d| d.fun_fx.chorus_depth = v),
            Slide::VoiceChorusMix => self.edit_voice_dsp(|d| d.fun_fx.chorus_mix = v),
            Slide::VoiceFlangerRate => self.edit_voice_dsp(|d| d.fun_fx.flanger_rate = 0.1 + v * 7.9),
            Slide::VoiceFlangerDepth => self.edit_voice_dsp(|d| d.fun_fx.flanger_depth = v),
            Slide::VoiceAlienRate => self.edit_voice_dsp(|d| d.fun_fx.alien_rate = 0.3 + v * 11.7),
            Slide::VoiceAlienDepth => self.edit_voice_dsp(|d| d.fun_fx.alien_depth = v),
        }
    }
    fn slide_end(&mut self, s: &Slide) {
        // A song is moved once, when the finger lifts.
        if let (Slide::Seek, Some(t)) = (s, &self.st.track) {
            let _ = self.to.media.send(lumo_platform::media::Cmd::Seek(t.position));
        }
    }

    fn drag_app(&mut self, n: usize, x: f32) {
        let Grab::App(id, _) = &self.grab else { return };
        let id = id.clone();
        let scale = self.screens[n].scale;
        let _ = self.screens[n].with(&self.st, self.motion, Slot::Bar(Island::Apps), |_, s| {
            s.page.held = Some(id.clone());
            s.page.carry(&id, x - s.rect.x, scale)
        });
        let Some(s) = self.screens[n].surface(Slot::Bar(Island::Apps)) else { return };
        let slots: Vec<(String, Rect)> = s
            .page
            .out
            .spots
            .iter()
            .filter_map(|p| Some((p.drag.clone()?, p.r.offset(s.rect.x, s.rect.y))))
            .collect();
        // Hold directly over the inner 60% center of another app/group to highlight a group drop target!
        let hovered_group_target = slots
            .iter()
            .find(|(other, r)| other != &id && (x - r.cx()).abs() < r.w * 0.30)
            .map(|(other, _)| other.clone());
        if self.st.group_drop_target != hovered_group_target {
            self.st.group_drop_target = hovered_group_target.clone();
            self.dirty |= topic::APPS;
        }
        if hovered_group_target.is_some() {
            return;
        }
        // Outside a tile's merge center: smoothly reorder along the bar.
        let centres: Vec<(String, f32)> = slots.iter().map(|(k, r)| (k.clone(), r.cx())).collect();
        let Some(from) = centres.iter().position(|c| c.0 == id) else { return };
        let to = drop_index(&centres.iter().map(|c| c.1).collect::<Vec<_>>(), from, x);
        if to != from {
            let place = |st: &State, k: &str| st.order.iter().position(|o| o == k);
            if let (Some(a), Some(b)) = (place(&self.st, &id), place(&self.st, &centres[to].0)) {
                move_item(&mut self.st.order, a, b);
                self.windows();
            }
        }
    }
    fn drop_app(&mut self, n: usize, id: &str) {
        let _ = self.screens[n].with(&self.st, self.motion, Slot::Bar(Island::Apps), |_, s| s.page.held = None);
        if let Some(target) = self.st.group_drop_target.take() {
            let at = At { monitor: self.screens[n].m.id, slot: Slot::Bar(Island::Apps), from: Rect::default(), x: 0.0, y: 0.0 };
            self.act(Act::BarGroupCreate(id.to_string(), target), at);
            return;
        }
        self.dirty |= topic::APPS;
        let pins: Vec<String> = self.st.order.iter().filter(|o| self.st.pins().contains(o)).cloned().collect();
        if pins != self.st.pins() {
            self.set(|c| c.bar.pins = Some(pins));
        }
    }
    fn drag_tray_app(&mut self, n: usize, slot: Slot, key: String, x: f32, y: f32) {
        let local = self.screens[n].surface(slot).map(|s| (x - s.rect.x, y - s.rect.y)).unwrap_or((x, y));
        let over = self.st.tray_hidden_rect.borrow().is_some_and(|r| r.contains(local.0, local.1));
        self.st.tray_drag_key = Some(key);
        if self.st.tray_drag_over_hidden != over {
            self.st.tray_drag_over_hidden = over;
        }
        self.dirty |= topic::VIEW;
    }
    /// Update live Start menu drag state (reorder on outer edges, stack into group on inner ~55% center,
    /// or pull out of an open group when dragged outside the group container).
    /// Accounts for `Body` scroll offset so dragging works identically on scrolled Start pages.
    fn drag_start_app(&mut self, n: usize, slot: Slot, app_id: String, from_group: Option<String>, x: f32, y: f32) {
        let (local, scroll_y) = self
            .screens[n]
            .surface(slot)
            .map(|s| ((x - s.rect.x, y - s.rect.y), s.page.body_scroll()))
            .unwrap_or(((x, y), 0.0));
        let tiles = self.st.start_tile_rects.borrow().clone();
        let group_rect = *self.st.start_group_rect.borrow();
        let target = resolve_start_drop(&app_id, from_group.as_deref(), (local.0, local.1 + scroll_y), local, &tiles, group_rect);
        self.st.start_drag = Some(StartDrag { app_id, from_group, pos: (local.0, local.1 + scroll_y), target });
        self.dirty |= topic::VIEW;
    }
    fn drop_start_app(&mut self, monitor: isize) {
        let Some(drag) = self.st.start_drag.take() else { return };
        if let Some(target) = drag.target {
            let at = At { monitor, slot: Slot::Pop, from: Rect::default(), x: drag.pos.0, y: drag.pos.1 };
            self.act(Act::StartDropApp { app_id: drag.app_id, from_group: drag.from_group, target }, at);
        } else {
            self.dirty |= topic::VIEW;
        }
    }
    fn drag_island(&mut self, n: usize, i: Island, x: f32) {
        self.shown.held = Some((i, x));
        self.dirty |= topic::VIEW;
        // The first island to the right of the pointer comes after it.
        let next = self.screens[n].bar.iter().filter(|b| b.0 != i && b.1.rect.cx() > x).min_by(|a, b| a.1.rect.x.total_cmp(&b.1.rect.x)).map(|b| b.0);
        let mut order = self.st.cfg.bar.order.clone();
        order.retain(|o| *o != i);
        let at = next.and_then(|k| order.iter().position(|o| *o == k)).unwrap_or(order.len());
        order.insert(at, i);
        if order != self.st.cfg.bar.order {
            self.set(|c| c.bar.order = order);
        }
    }

    fn wheel(&mut self, h: isize, delta: i32, sx: i32, sy: i32) {
        let Some(n) = self.index(h) else { return };
        let (x, y) = self.screens[n].desktop_point(sx, sy);
        let Some((slot, place)) = self.screens[n].hit(&self.st, x, y) else { return };
        let what = self.screens[n].surface(slot).map(|s| s.what.clone());
        let now = Instant::now();
        self.vwheel_at = Some(now);

        let mut step_wheel = |target: &str, unit: i32| -> i32 {
            if self.turned_target != target
                || self.turned_at.is_some_and(|t| now.saturating_duration_since(t) > Duration::from_millis(220))
            {
                self.turned = 0;
                self.turned_target = target.to_string();
            }
            self.turned_at = Some(now);
            self.turned += delta;
            let steps = self.turned / unit;
            if steps != 0 {
                self.turned -= steps * unit;
            }
            steps
        };

        // 1. Scrolling vertically on `Island::Activity`:
        //    - `Shift + Wheel` always cycles live activities (`Call` / `Party` / `Recording` / SMTC).
        //    - When 2+ activities exist and NOT hovering inline audio controls (mute/deafen/leave/stop),
        //      plain vertical scroll smoothly cycles between live activities!
        //    - Hovering mute/deafen/leave/stop OR with only 1 activity adjusts that app's WASAPI volume (±3%).
        if matches!(what, Some(What::Island(Island::Activity))) {
            let over_inline_audio = place
                .and_then(|p| self.screens[n].spot(slot, p))
                .is_some_and(|(sp, _)| matches!(sp.act, Act::ToggleMicMute | Act::ToggleCallMute | Act::CallHangUp | Act::StopRecording));
            let should_cycle = win::held(VK_SHIFT) || (self.st.live_activities().len() >= 2 && !over_inline_audio);
            if should_cycle {
                let steps = step_wheel("activity:cycle", 120);
                if steps != 0 {
                    let dir: i8 = if steps > 0 { -1 } else { 1 };
                    self.cycle_activity(dir, self.screens[n].m.id);
                }
                return;
            }
            let steps = step_wheel("activity:vol", 120);
            if steps != 0 {
                if let Some(app) = self.st.activity_audio_app() {
                    self.app_volume(app, steps * 3);
                } else {
                    self.volume(steps * 2);
                }
            }
            return;
        }

        // 2. "Too loud? Scroll on it." — Scrolling vertically over ANY running app icon in `Island::Apps`
        //    adjusts that app's WASAPI volume naturally (`delta > 0` UP = louder, `±3%` per 120 notch).
        if matches!(what, Some(What::Island(Island::Apps))) {
            let hovered_app = place
                .and_then(|p| self.screens[n].spot(slot, p))
                .and_then(|(sp, _)| match &sp.act {
                    Act::App(id) => Some(id.clone()),
                    _ => None,
                })
                .filter(|id| self.st.tasks.iter().any(|t| t.id == *id && !t.windows.is_empty()));
            if let Some(app) = hovered_app {
                let target_key = format!("app:{app}");
                let steps = step_wheel(&target_key, 120);
                if steps != 0 {
                    self.app_volume(app, steps * 3);
                }
                return;
            }
        }

        // 3. Scrolling vertically on `Island::Pill`, `Status`, or `Clock` adjusts master volume naturally (`±2%` per 120 notch).
        let bar = matches!(what, Some(What::Island(Island::Pill | Island::Status | Island::Clock)));
        if bar {
            let steps = step_wheel("master:vol", 120);
            if steps != 0 {
                self.volume(steps * 2);
            }
            return;
        }

        // 4. Inside `What::Music` / `What::Call`, `Shift + Wheel` explicitly cycles live activities.
        if matches!(what, Some(What::Music | What::Call)) && win::held(VK_SHIFT) && self.st.live_activities().len() > 1 {
            let steps = step_wheel("panel:cycle", 120);
            if steps != 0 {
                self.cycle_activity(if steps > 0 { -1 } else { 1 }, self.screens[n].m.id);
            }
            return;
        }

        // 5. Inside `What::Settings(_)`, scrolling while pointing over the left navigation rail
        //    smoothly glides the settings tabs list instead of scrolling the right-hand content pane.
        if matches!(what, Some(What::Settings(_))) {
            if let Some(sr) = self.screens[n].surface(slot).map(|s| s.rect) {
                let local_x = x - sr.x;
                let local_y = y - sr.y;
                if (0.0..=crate::views::settings::NAV).contains(&local_x) && (0.0..=sr.h).contains(&local_y) {
                    let max_s = crate::views::settings::nav_max_scroll(sr.h);
                    if max_s > 0.0 {
                        let step = -delta as f32 / 120.0 * 64.0;
                        let base = if (self.st.settings_tab_scroll_target - self.st.settings_tab_scroll).abs() > 0.5 {
                            self.st.settings_tab_scroll_target
                        } else {
                            self.st.settings_tab_scroll
                        };
                        let next_target = (base + step).clamp(0.0, max_s);
                        if (next_target - self.st.settings_tab_scroll).abs() > 0.05 {
                            self.st.settings_tab_scroll_target = next_target;
                            // Advance first smooth step immediately for zero perceived latency, then glide at 60Hz!
                            let diff = next_target - self.st.settings_tab_scroll;
                            if diff.abs() <= 1.2 {
                                self.st.settings_tab_scroll = next_target;
                            } else {
                                self.st.settings_tab_scroll += diff * 0.34;
                                self.after(Tick::SettingsNavScroll, 14);
                            }
                            self.dirty |= topic::VIEW;
                            self.point(n, Some((x, y)));
                        }
                    }
                    return;
                }
            }
        }

        let scrolled = self
            .screens[n]
            .with(&self.st, self.motion, slot, |cx, s| {
                let what = s.what.clone();
                s.page.scroll(cx, &what, -delta as f32 / 120.0 * NOTCH)
            })
            .and_then(Result::ok)
            .unwrap_or(false);
        // Clear stale scrolled-body hover ONCE when scrolling starts instead of churning
        // `self.hover = None; self.point(...)` at 60–120Hz on every precision-touchpad packet.
        if scrolled {
            if matches!(self.hover, Some((w, sl, Some(Place::Body(_)))) if w == h && sl == slot) {
                let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| s.page.hover(cx, None));
                self.hover = Some((h, slot, None));
            }
            if self.panel() == Some(&What::Clips) {
                self.point(n, Some((x, y)));
                self.point_clip();
            }
        }
    }
    /// Precision touchpad two-finger horizontal swipe & tilt-wheel pagination (`WM_MOUSEHWHEEL`).
    /// Accumulates fractional touchpad packets cleanly and enforces a 250ms per-page cooldown so
    /// one horizontal flick advances cleanly by exactly one page with `play::page_swipe_in`.
    fn hwheel(&mut self, h: isize, delta: i32, sx: i32, sy: i32) {
        if delta == 0 || self.shown.menu.is_some() {
            return;
        }
        let Some(n) = self.index(h) else { return };
        let (x, y) = self.screens[n].desktop_point(sx, sy);
        let Some((slot, _)) = self.screens[n].hit(&self.st, x, y) else {
            return;
        };
        let hit_what = self.screens[n].surface(slot).map(|s| s.what.clone());
        let now = Instant::now();
        // Suppress incidental horizontal wobble right after a vertical scroll gesture.
        if self.vwheel_at.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(180)) {
            self.hwheel_acc = 0;
            return;
        }
        if self.hwheel_cooldown.is_some_and(|until| now < until) {
            return;
        }
        if self.hwheel_at.is_some_and(|t| now.saturating_duration_since(t) > Duration::from_millis(200))
            || (self.hwheel_acc != 0 && self.hwheel_acc.signum() != delta.signum())
        {
            self.hwheel_acc = 0;
        }
        self.hwheel_acc = self.hwheel_acc.saturating_add(delta);
        self.hwheel_at = Some(now);
        const THRESHOLD: i32 = 150;
        if self.hwheel_acc.abs() < THRESHOLD {
            return;
        }
        let dir: i8 = if self.hwheel_acc > 0 { 1 } else { -1 };
        self.hwheel_acc = 0;
        self.hwheel_cooldown = Some(now + Duration::from_millis(320));
        // Horizontal swipe directly on `Island::Activity` or inside `What::Music`/`What::Call`
        // cycles seamlessly across all live activities (Calls, Recordings, SMTC media sessions)!
        if matches!(hit_what, Some(What::Island(Island::Activity) | What::Music | What::Call)) {
            self.cycle_activity(dir, self.screens[n].m.id);
            return;
        }
        let at = self.keyboard();
        match self.panel().cloned() {
            Some(What::Quick(Quick::Main)) => {
                let next = (self.st.quick_page as i8 + dir).clamp(0, 1) as u8;
                if next != self.st.quick_page {
                    self.act(Act::QuickPage(next), at);
                }
            }
            Some(What::Quick(Quick::Look)) => {
                self.act(Act::LookStep(dir as i32), at);
            }
            Some(What::Start) if self.st.draft(Field::Search).trim().is_empty() && self.st.open_group.is_none() && !self.st.start_all_apps && !self.st.start_editing => {
                let grouped: std::collections::HashSet<&str> = self
                    .st
                    .cfg
                    .bar
                    .start_groups
                    .iter()
                    .flat_map(|g| g.apps.iter().map(|s| s.as_str()))
                    .collect();
                let loose = crate::views::start::pinned(&self.st).into_iter().filter(|id| !grouped.contains(id.as_str())).count();
                let count = self.st.cfg.bar.start_groups.len() + loose;
                let pages = count.div_ceil(12).max(1);
                let next = (self.st.start_page as isize + dir as isize).clamp(0, (pages - 1) as isize) as usize;
                if next != self.st.start_page {
                    self.act(Act::StartPage(next), at);
                }
            }
            Some(What::Mail) if !self.st.mail.setup && self.st.mail.open_uid.is_none() => {
                let all = lumo_platform::mail::MailFolder::ALL;
                let cur = all.iter().position(|f| *f == self.st.mail.folder).unwrap_or(0) as isize;
                let next_idx = (cur + dir as isize).clamp(0, (all.len() - 1) as isize) as usize;
                let next = all[next_idx];
                if next != self.st.mail.folder {
                    self.act(Act::MailFolder(next), at);
                }
            }
            Some(What::Clips) => {
                let all = lumo_core::stash::Sort::ALL;
                let cur = all.iter().position(|s| *s == self.st.sort).unwrap_or(0) as isize;
                let next_idx = (cur + dir as isize).clamp(0, (all.len() - 1) as isize) as usize;
                let next = all[next_idx];
                if next != self.st.sort {
                    self.act(Act::Sort(next), at);
                }
            }
            Some(What::Voice) if self.st.voice.page == VoicePage::Mixer => {
                let next = if dir > 0 { VoiceMixerSlide::Outputs } else { VoiceMixerSlide::Input };
                if next != self.st.voice.mixer_slide {
                    self.act(Act::VoiceSetMixerSlide(next), at);
                }
            }
            Some(What::Settings(cur_page)) => {
                let pages: Vec<Page> = Page::PERSONALIZE_GROUPS.iter().flat_map(|(_, ps)| ps.iter().copied()).collect();
                if let Some(pos) = pages.iter().position(|p| *p == cur_page) {
                    let next_idx = (pos as isize + dir as isize).clamp(0, (pages.len() - 1) as isize) as usize;
                    if next_idx != pos {
                        self.st.page_swipe_dir = dir;
                        self.open(What::Settings(pages[next_idx]), Some(self.screens[n].m.id), None);
                    }
                }
            }
            _ => {}
        }
    }
    /// Louder or quieter for a specific app (or fallback to master), showing the inline 1.4s pill OSD.
    pub fn app_volume(&mut self, app: String, delta: i32) {
        let _ = self.to.audio.send(audio::Cmd::SessionStep { app, delta });
    }
    /// Louder or quieter, and show how much.
    pub fn volume(&mut self, steps: i32) {
        let _ = self.to.audio.send(audio::Cmd::Step(steps));
        self.st.sound.volume = (self.st.sound.volume + steps as f32 / 100.0).clamp(0.0, 1.0);
        if steps > 0 {
            self.st.sound.muted = false;
        }
        self.st.app_vol_osd = None;
        self.volume_shown();
    }
    pub fn volume_shown(&mut self) {
        self.st.volume_until = Some(Instant::now() + Duration::from_millis(1500));
        self.dirty |= topic::SOUND | topic::PILL;
    }
    /// Show the sleek inline Brightness OSD pill for 1.5 seconds.
    pub fn brightness_shown(&mut self, level: f32) {
        self.st.brightness_osd = Some((level.clamp(0.0, 1.0), Instant::now() + Duration::from_millis(1500)));
        self.dirty |= topic::SOUND | topic::PILL;
    }

    // Text.

    /// The field that has the caret when nothing else does.
    fn home_field(&self) -> Option<Field> {
        match self.panel()? {
            What::Start => Some(Field::Search),
            What::Clips => Some(Field::Clips),
            _ => None,
        }
    }
    fn composing(&self) -> bool {
        self.st.field.and_then(|f| self.st.drafts.get(&f)).is_some_and(TextBox::composing)
    }
    fn cancel_ime(&mut self) {
        if let Some(f) = self.st.field {
            if let Some(t) = self.st.drafts.get_mut(&f) {
                if t.preedit.take().is_some() {
                    self.dirty |= topic::EDIT;
                }
            }
        }
        if let Some((n, _)) = self.front() {
            win::cancel_ime(self.screens[n].input);
        }
    }
    pub fn set_field(&mut self, f: Option<Field>) {
        if self.st.field == f {
            return;
        }
        let prev = self.st.field;
        self.cancel_ime();
        self.commit_field();
        self.st.field = f;
        if let Some(f) = f {
            self.st.drafts.entry(f).or_default();
        }
        // Temporarily clear WS_EX_NOACTIVATE while editing a text field so clicking/typing
        // inside floating Toasts or Notification reply boxes reliably captures keyboard focus!
        if !self.run.hands_off {
            if f.is_some() {
                if let Some((n, _)) = self.front() {
                    let h = self.screens[n].input;
                    let front_now = wins::foreground();
                    if !self.screens.iter().any(|s| s.input == front_now) {
                        self.before = front_now;
                    }
                    win::focus_edit(h, true);
                }
            } else if prev.is_some() {
                for s in &self.screens {
                    win::focus_edit(s.input, false);
                }
            }
        }
        self.dirty |= topic::EDIT;
    }
    fn place_caret(&mut self, n: usize, slot: Slot, f: Field, x: f32, select: bool) {
        if self.composing() {
            self.cancel_ime();
        }
        let Some((left, size)) = self.screens[n].surface(slot).and_then(|s| s.page.edit(f).map(|(r, q)| (r.x + s.rect.x, q))) else { return };
        let sh = self.gfx.shared.clone();
        let Some(t) = self.st.drafts.get_mut(&f) else { return };
        let shown = if matches!(f, Field::WifiPassword | Field::MailPassword | Field::AiSecret | Field::VaultPassword | Field::VaultApiSecret) {
            "•".repeat(t.len())
        } else {
            t.text.replace('\n', "↵")
        };
        t.place(sh.char_at(&shown, size, 500, x - left), select);
        self.dirty |= topic::EDIT;
    }
    /// Typing into a field; `true` when it changed the text.
    fn edit_key(&mut self, f: Field, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        let host = self.link_host();
        let t = self.st.drafts.entry(f).or_default();
        let before = t.text.clone();
        match k {
            VK_LEFT => t.go(if ctrl { Move::WordLeft } else { Move::Left }, shift),
            VK_RIGHT => t.go(if ctrl { Move::WordRight } else { Move::Right }, shift),
            VK_HOME => t.go(Move::Start, shift),
            VK_END => t.go(Move::End, shift),
            VK_BACK => t.delete(if ctrl { Move::WordLeft } else { Move::Left }),
            VK_DELETE => t.delete(if ctrl { Move::WordRight } else { Move::Right }),
            VK_A if ctrl => t.select_all(),
            VK_C | VK_X | VK_INSERT if ctrl => {
                let s = t.selected();
                // A password is never copied out.
                if !s.is_empty() && !matches!(f, Field::WifiPassword | Field::MailPassword | Field::AiSecret | Field::VaultPassword | Field::VaultApiSecret) {
                    clipboard::write(host, &clipboard::Clip::Text(s));
                    if k == VK_X {
                        t.insert("");
                    }
                }
            }
            VK_V if ctrl => {
                if let Some(clipboard::Clip::Text(s)) = clipboard::read(host) {
                    t.insert(&s);
                }
            }
            _ => return false,
        }
        self.dirty |= topic::EDIT;
        self.st.drafts[&f].text != before
    }
    pub fn ime(&mut self, ime: win::Ime) {
        if self.shown.menu.is_some() {
            return;
        }
        if self.st.field.is_none() {
            self.set_field(self.home_field());
        }
        let Some(f) = self.st.field else { return };
        self.show_focus(None);
        match ime {
            win::Ime::Preedit(s, cursor) => {
                self.st.drafts.entry(f).or_default().set_preedit(&s, cursor);
                self.dirty |= topic::EDIT;
            }
            win::Ime::Commit(s) => {
                let changed = !s.is_empty();
                self.st.drafts.entry(f).or_default().commit_preedit(&s);
                self.dirty |= topic::EDIT;
                if changed {
                    self.edited(f);
                }
            }
            win::Ime::End => {
                if let Some(t) = self.st.drafts.get_mut(&f) {
                    if t.preedit.take().is_some() {
                        self.dirty |= topic::EDIT;
                    }
                }
            }
        }
    }
    pub fn typed(&mut self, c: char) {
        if self.key_used || c.is_control() || win::held(VK_CONTROL) && !win::held(VK_MENU) {
            return;
        }
        if self.shown.menu.is_some() {
            return;
        }
        if self.st.field.is_none() {
            if self.panel() == Some(&What::Switcher) {
                self.show_focus(None);
                self.st.drafts.entry(Field::Filter).or_default().insert(c.encode_utf8(&mut [0; 4]));
                self.filter_switcher();
                return;
            }
            if matches!(self.panel(), Some(What::Tools | What::Calc)) {
                let tok = match c {
                    '0'..='9' | '.' | '+' | '-' | '%' | '(' | ')' => Some(c.to_string()),
                    '*' | 'x' | 'X' => Some("×".into()),
                    '/' => Some("÷".into()),
                    '=' => Some("=".into()),
                    'c' | 'C' => Some("C".into()),
                    _ => None,
                };
                if let Some(tok) = tok {
                    self.act(Act::CalcKey(tok), self.keyboard());
                    return;
                }
            }
            if self.panel() == Some(&What::Convert) && (c.is_ascii_digit() || matches!(c, '.' | ',' | '-')) {
                self.set_field(Some(Field::Convert));
            }
            self.set_field(self.home_field());
        }
        let Some(f) = self.st.field else { return };
        self.show_focus(None);
        self.st.drafts.entry(f).or_default().insert(c.encode_utf8(&mut [0; 4]));
        self.dirty |= topic::EDIT;
        self.edited(f);
    }
    /// The text of a field is different now.
    pub fn edited(&mut self, f: Field) {
        match f {
            Field::Search => {
                (self.st.results, self.st.selected, self.st.search_selected) = (crate::search::results(&self.st, self.st.draft(f)), 0, 0);
                self.later(Tick::Files, 120);
                self.dirty |= topic::SEARCH;
            }
            Field::Town => self.later(Tick::Towns, 350),
            Field::Filter => self.filter_switcher(),
            Field::Clips => self.first_clip(),
            Field::Convert | Field::SettingsSearch | Field::SpaceApp | Field::Habit | Field::VaultSearch => {
                if f == Field::VaultSearch {
                    self.st.vault.last_activity = Instant::now();
                }
                self.dirty |= topic::VIEW;
            }
            Field::MailEmail => {
                let email = self.st.draft(Field::MailEmail).trim().to_string();
                if email.contains('@') {
                    let preset = lumo_platform::mail::detect_provider(&email);
                    self.st.mail.detected = Some(preset);
                    self.st.mail.provider = Some(preset.provider);
                    self.st.mail.custom_imap = preset.provider == lumo_platform::mail::Provider::Custom;
                    if !preset.host.is_empty() {
                        self.st.drafts.insert(Field::MailHost, TextBox::new(preset.host));
                    }
                    self.st.drafts.insert(Field::MailPort, TextBox::new(&preset.port.to_string()));
                }
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Field::SpaceName => {
                let name = self.st.draft(Field::SpaceName).to_string();
                if let Some(d) = &mut self.st.space_draft {
                    d.name = name;
                }
                self.dirty |= topic::VIEW;
            }
            Field::GroupName => {
                let name = self.st.draft(Field::GroupName).to_string();
                if let Some(gid) = self.st.open_group.clone() {
                    self.set(|c| {
                        if let Some(g) = c.bar.start_groups.iter_mut().find(|g| g.id == gid) {
                            g.name = name;
                        }
                    });
                }
            }
            Field::NoteTitle | Field::NoteBody => self.sync_active_note(),
            Field::Accent => {
                let t = self.st.draft(Field::Accent).trim().to_string();
                let parsed = if t.is_empty() {
                    Some(String::new())
                } else if t.eq_ignore_ascii_case("windows") {
                    Some("windows".into())
                } else {
                    lumo_core::color::Color::parse(&t).map(|c| c.hex())
                };
                if let Some(v) = parsed {
                    self.set(|c| c.look.accent = v);
                }
            }
            _ => {}
        }
    }

    // The keyboard.

    fn key_down(&mut self, k: u16) {
        let k = VIRTUAL_KEY(k);
        self.key_used = false;
        if self.st.voice_ptt_capturing {
            self.st.voice_ptt_capturing = false;
            if k != VK_ESCAPE && k.0 != 0 && k.0 <= 0xFE {
                self.st.cfg.voice.ptt_vk = k.0 as u32;
                self.push_voice_live();
                self.save_voice_debounced();
            }
            self.dirty |= topic::VIEW;
            self.key_used = true;
            return;
        }
        if self.composing() {
            return;
        }
        let (ctrl, shift) = (win::held(VK_CONTROL), win::held(VK_SHIFT));
        if self.shown.panel.is_none() && self.shown.menu.is_none() {
            return;
        }
        let menu = self.shown.menu.is_some();
        let searching = self.panel() == Some(&What::Start) && !self.st.draft(Field::Search).trim().is_empty();
        if !menu && self.panel() == Some(&What::Switcher) && self.st.field.is_none() {
            match k {
                VK_ESCAPE if !self.st.draft(Field::Filter).is_empty() => {
                    self.st.drafts.insert(Field::Filter, TextBox::default());
                    self.filter_switcher();
                    return;
                }
                VK_ESCAPE => return self.close(true),
                VK_LEFT | VK_UP => return self.choose(-1),
                VK_RIGHT | VK_DOWN => return self.choose(1),
                VK_TAB => return self.choose(if shift { -1 } else { 1 }),
                VK_RETURN => {
                    if let Some(&h) = self.st.switch.get(self.st.selected) {
                        self.act(Act::Window(h), self.keyboard());
                    } else {
                        self.close(true);
                    }
                    return;
                }
                VK_DELETE => {
                    if let Some(&h) = self.st.switch.get(self.st.selected) {
                        self.act(Act::CloseWindow(h), self.keyboard());
                    }
                    return;
                }
                VK_BACK if !self.st.draft(Field::Filter).is_empty() => {
                    self.st.drafts.entry(Field::Filter).or_default().delete(Move::Left);
                    self.filter_switcher();
                    return;
                }
                _ => {}
            }
        }
        if !menu && self.panel() == Some(&What::ShotEditor) {
            if self.st.field == Some(Field::EditorText) {
                if k == VK_ESCAPE {
                    self.st.editor.text_at = None;
                    self.st.drafts.remove(&Field::EditorText);
                    self.set_field(None);
                    self.dirty |= topic::VIEW | topic::EDIT;
                    return;
                }
            } else {
                match k {
                    VK_Z if ctrl && shift => {
                        self.act(Act::EditorRedo, self.keyboard());
                        return;
                    }
                    VK_Z if ctrl => {
                        self.act(Act::EditorUndo, self.keyboard());
                        return;
                    }
                    VK_Y if ctrl => {
                        self.act(Act::EditorRedo, self.keyboard());
                        return;
                    }
                    VK_C if ctrl => {
                        self.act(Act::EditorCopy, self.keyboard());
                        return;
                    }
                    VK_S if ctrl => {
                        self.act(Act::EditorSave, self.keyboard());
                        return;
                    }
                    VK_ESCAPE => {
                        self.close(true);
                        return;
                    }
                    _ => {}
                }
            }
        }
        match k {
            VK_Z if ctrl && !menu && self.st.active_undo().is_some() && self.can_undo_shortcut() => {
                self.act(Act::UndoDelete, self.keyboard());
                return;
            }
            VK_ESCAPE if menu => return self.close_menu(),
            VK_ESCAPE => {
                match self.st.field {
                    Some(f) if !self.st.draft(f).is_empty() && matches!(f, Field::Search | Field::Filter | Field::Clips | Field::SettingsSearch | Field::VaultSearch) => {
                        self.st.drafts.insert(f, TextBox::default());
                        self.dirty |= topic::EDIT;
                        self.edited(f);
                    }
                    Some(Field::WifiPassword) => {
                        self.set_field(None);
                        self.forget_password();
                        self.dirty |= topic::VIEW;
                    }
                    Some(Field::MailReply) => {
                        self.st.mail.reply_open = false;
                        self.set_field(None);
                        self.dirty |= topic::MAIL | topic::VIEW;
                    }
                    Some(Field::MailForwardTo | Field::MailForwardNote) => {
                        self.st.mail.forward_open = false;
                        self.set_field(None);
                        self.dirty |= topic::MAIL | topic::VIEW;
                    }
                    _ => self.close(true),
                }
                return;
            }
            _ if self.clips_key(k, ctrl) => return,
            VK_TAB => return self.step(if shift { -1 } else { 1 }),
            VK_UP | VK_DOWN if menu => return self.step(if k == VK_UP { -1 } else { 1 }),
            VK_UP | VK_DOWN if searching && self.focus.is_none() => {
                let n = self.st.results.len().min(crate::views::start::ROWS);
                if n > 0 {
                    let next = (self.st.selected + if k == VK_UP { n - 1 } else { 1 }) % n;
                    self.st.selected = next;
                    self.st.search_selected = next;
                    self.dirty |= topic::SEARCH;
                }
                return;
            }
            VK_RETURN if self.focus.is_none() => {
                if searching {
                    let hit = self.st.results.get(self.st.selected).cloned();
                    if let Some(h) = hit {
                        let admin = h.more.iter().find(|m| ctrl && matches!(m.2, Act::Admin(_))).map(|m| m.2.clone());
                        self.act(admin.unwrap_or(h.act), self.keyboard());
                    }
                } else if let Some(f) = self.st.field {
                    self.submit(f);
                } else if matches!(self.panel(), Some(What::Tools | What::Calc)) {
                    self.act(Act::CalcKey("=".into()), self.keyboard());
                } else if let Some(What::Welcome(n)) = self.panel() {
                    let next = if *n < 2 { Act::Open(What::Welcome(n + 1)) } else { Act::Close };
                    self.act(next, self.keyboard());
                }
                return;
            }
            VK_BACK if !menu && self.st.field.is_none() && matches!(self.panel(), Some(What::Tools | What::Calc)) => {
                self.act(Act::CalcKey("B".into()), self.keyboard());
                return;
            }
            VK_DELETE if !menu && self.st.field.is_none() && matches!(self.panel(), Some(What::Tools | What::Calc)) => {
                self.act(Act::CalcKey("C".into()), self.keyboard());
                return;
            }
            VK_C if ctrl && !menu && self.st.field.is_none() && matches!(self.panel(), Some(What::Tools | What::Calc)) => {
                self.act(Act::CalcCopy, self.keyboard());
                return;
            }
            VK_RETURN | VK_SPACE if self.focus.is_some() => {
                self.key_used = true;
                return self.press_focus(false);
            }
            VK_APPS | VK_F10 if (k == VK_APPS || shift) && !menu => return self.press_focus(true),
            _ => {}
        }
        if let (Some(f), None) = (self.st.field, self.focus) {
            if self.edit_key(f, k, ctrl, shift) {
                self.edited(f);
            }
            if !matches!(k, VK_UP | VK_DOWN) {
                return;
            }
        }
        match k {
            VK_LEFT | VK_RIGHT if self.nudge(if k == VK_LEFT { -0.05 } else { 0.05 }) => {}
            VK_LEFT => self.go(-1.0, 0.0),
            VK_RIGHT => self.go(1.0, 0.0),
            VK_UP => self.go(0.0, -1.0),
            VK_DOWN => self.go(0.0, 1.0),
            _ => {}
        }
    }
    /// An action started from the keyboard happens on the open panel.
    pub fn keyboard(&self) -> At {
        let monitor = self.shown.panel.as_ref().map_or(self.st.monitor, |p| p.monitor);
        let r = self.screens.iter().find(|s| s.m.id == monitor).and_then(|s| s.island(Island::Pill)).unwrap_or_default();
        At { monitor, slot: Slot::Pop, from: r, x: r.cx(), y: r.y }
    }
    /// The surface that has the keyboard.
    pub fn front(&self) -> Option<(usize, Slot)> {
        let p = self.shown.menu.as_ref().or(self.shown.panel.as_ref())?;
        let n = self.screens.iter().position(|s| s.m.id == p.monitor)?;
        let slot = [Slot::Menu, Slot::Sheet, Slot::Pop].into_iter().find(|s| self.screens[n].surface(*s).is_some());
        Some((n, slot.or_else(|| crate::overlay::grows_from(&self.st, &p.what).map(Slot::Bar))?))
    }
    /// Move the focus along the reading order.
    fn step(&mut self, by: isize) {
        let Some((n, slot)) = self.front() else { return };
        let Some(s) = self.screens[n].surface(slot) else { return };
        let all = s.page.order();
        if all.is_empty() {
            return;
        }
        let now = self.focus.filter(|f| f.1 == slot).and_then(|f| all.iter().position(|p| *p == f.2));
        let next = match now {
            Some(i) => (i as isize + by).rem_euclid(all.len() as isize) as usize,
            None if by < 0 => all.len() - 1,
            // From a field to what comes after it.
            None => {
                let field = self.st.field.and_then(|f| all.iter().position(|p| matches!(s.page.spot(*p).map(|s| &s.act), Some(Act::Field(g)) if *g == f)));
                field.map_or(0, |i| (i + 1) % all.len())
            }
        };
        self.focus_on(n, slot, all[next]);
    }
    /// Move the focus to the nearest place in a direction.
    fn go(&mut self, dx: f32, dy: f32) {
        let Some((n, slot)) = self.front() else { return };
        let Some(s) = self.screens[n].surface(slot) else { return };
        let all: Vec<(Place, Rect)> = s.page.order().into_iter().filter_map(|p| Some((p, s.page.place(p)?))).collect();
        let here = match self.focus.filter(|f| f.1 == slot).and_then(|f| s.page.place(f.2)) {
            Some(r) => r,
            None => match self.st.field.and_then(|f| s.page.edit(f)) {
                Some((r, _)) => r,
                None => return self.step(1),
            },
        };
        let best = all
            .into_iter()
            .filter_map(|(p, r)| {
                let (ox, oy) = (r.cx() - here.cx(), r.cy() - here.cy());
                let (along, across) = if dx != 0.0 { (ox * dx, (oy.abs() - (r.h + here.h) / 2.0).max(0.0)) } else { (oy * dy, (ox.abs() - (r.w + here.w) / 2.0).max(0.0)) };
                let edge = if dx != 0.0 { along - (r.w + here.w) / 2.0 } else { along - (r.h + here.h) / 2.0 };
                (edge > -4.0 && along > 1.0).then(|| (p, edge.max(0.0) + across * 3.0 + if dx != 0.0 { oy.abs() } else { ox.abs() } * 0.2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((p, _)) = best {
            self.focus_on(n, slot, p);
        }
    }
    fn focus_on(&mut self, n: usize, slot: Slot, p: Place) {
        let act = self.screens[n].spot(slot, p).map(|s| s.0.act.clone());
        if let Some(Act::Field(f)) = act {
            // A field shows its own caret.
            self.show_focus(None);
            self.set_field(Some(f));
            return;
        }
        if self.st.field.is_some() && self.st.field != self.home_field() {
            self.set_field(None);
        }
        self.show_focus(Some((self.screens[n].input, slot, p)));
    }
    pub fn show_focus(&mut self, f: Option<(isize, Slot, Place)>) {
        if f.is_none() && self.focus.is_none() {
            return;
        }
        if let Some((w, slot, _)) = self.focus.filter(|o| f.is_none_or(|n| (n.0, n.1) != (o.0, o.1))) {
            if let Some(n) = self.index(w) {
                let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| s.page.focus(cx, &s.what.clone(), None));
            }
        }
        self.focus = f;
        if let Some((w, slot, p)) = f {
            if let Some(n) = self.index(w) {
                let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| s.page.focus(cx, &s.what.clone(), Some(p)));
                self.focus_name = self.screens[n].spot(slot, p).map(|s| s.0.label.clone()).unwrap_or_default();
            }
        }
        crate::uia::focused(self);
    }
    fn press_focus(&mut self, menu: bool) {
        let Some((w, slot, p)) = self.focus else { return };
        let Some(n) = self.index(w) else { return };
        let Some((s, r)) = self.screens[n].spot(slot, p).map(|(s, r)| (s.clone(), r)) else { return };
        // Shift+F10 opens the normal menu, never the Shift+right click action (End task).
        let act = if menu { s.alt } else { s.act };
        let (x, y) = if matches!(act, Act::Tray(_) | Act::TrayMenu(_)) { r.center_point() } else { (r.x, r.bottom()) };
        self.act(act, At { monitor: self.screens[n].m.id, slot, from: r, x, y });
    }
    /// Arrow keys on a slider change it.
    fn nudge(&mut self, by: f32) -> bool {
        let Some((w, slot, p)) = self.focus else { return false };
        let Some(n) = self.index(w) else { return false };
        let Some((Act::Slide(s), v)) = self.screens[n].spot(slot, p).map(|(s, _)| (s.act.clone(), s.value)) else { return false };
        self.slide_to(&s, (v + by).clamp(0.0, 1.0));
        self.slide_end(&s);
        true
    }
    /// After repainting: places have new numbers or are gone, and pages may be new.
    pub fn check_focus(&mut self) {
        // A list changed under its chrome: a place kept by number would be another control.
        let swapped: Vec<(isize, Slot)> = self.screens.iter_mut().flat_map(|s| s.swapped().into_iter().map(move |slot| (s.input, slot))).collect();
        if let Some((w, slot, p)) = self.focus.filter(|f| swapped.contains(&(f.0, f.1))) {
            // The tab that was pressed is still there, and the keyboard goes on from it.
            let name = self.index(w).and_then(|n| self.screens[n].spot(slot, p)).map(|s| s.0.label.as_str());
            if name != Some(self.focus_name.as_str()) {
                self.show_focus(None);
            }
        }
        if self.hover.is_some_and(|h| swapped.contains(&(h.0, h.1))) {
            self.hover = None;
        }
        if std::mem::take(&mut self.focus_tray) && self.panel() == Some(&What::Quick(Quick::Main)) && self.shown.menu.is_none() {
            if let Some((n, slot)) = self.front() {
                let p = self.screens[n].surface(slot).and_then(|s| first_tray(s.page.order().into_iter().filter_map(|p| Some((p, &s.page.spot(p)?.act)))));
                if let Some(p) = p {
                    self.focus_on(n, slot, p);
                }
            }
        } else if let Some((w, slot, p)) = self.focus {
            let there = self.index(w).is_some_and(|n| self.screens[n].spot(slot, p).is_some());
            self.show_focus(there.then_some((w, slot, p)));
        }
        if let (Some((w, x, y)), Grab::None) = (self.pointer, &self.grab) {
            if let Some(n) = self.index(w) {
                let over = self.hover;
                let hit = self.screens[n].hit(&self.st, x, y).map(|(s, p)| (w, s, p));
                if hit == over {
                    if let Some((_, slot, place)) = over {
                        let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| s.page.hover(cx, place));
                    }
                } else {
                    self.point(n, Some((x, y)));
                }
            }
        }
        if self.st.field.is_some() {
            if let Some((n, slot)) = self.front() {
                let s = &self.screens[n];
                if let Some(r) = s.surface(slot).and_then(|f| Some(f.page.caret()?.offset(f.rect.x, f.rect.y))) {
                    let r = crate::surface::px(r, s.scale);
                    win::caret(s.input, r.x as i32 - s.input_bounds.0, r.y as i32 - s.input_bounds.1, r.h as i32);
                }
            }
        }
    }

    // Keys pressed anywhere, from the hook.

    pub fn key(&mut self, k: keys::Key) {
        use keys::Key;
        let toggle = |a: &mut App, w: What, any: bool| {
            let here = a.here();
            let open = a.shown.panel.as_ref().filter(|_| !a.soft).map(|p| (&p.what, p.monitor));
            match answer(open, &w, here, any) {
                Answer::Close => a.close(true),
                Answer::Open => a.open(w, Some(here), None),
                Answer::Move => {
                    // The keyboard goes back to the same window as before.
                    let before = a.before;
                    a.close(false);
                    a.before = before;
                    a.open(w, Some(here), None)
                }
            }
        };
        match k {
            Key::Win => toggle(self, What::Start, true),
            Key::Search => toggle(self, What::Start, false),
            Key::Clips => toggle(self, What::Clips, false),
            Key::Sound => toggle(self, What::Quick(Quick::Sound), false),
            Key::Quick => toggle(self, What::Quick(Quick::Main), false),
            Key::Notifications => toggle(self, What::Notifications, false),
            Key::TaskManager => toggle(self, What::Tasks, false),
            Key::Capture => self.start_capture(lumo_core::config::CaptureMode::Region),
            Key::CaptureRecord => self.start_capture(lumo_core::config::CaptureMode::Record),
            Key::Tray => {
                self.open(What::Background, Some(self.here()), None);
                self.focus_tray = true;
            }
            Key::App(n, new) => {
                // Counted along the bar of the main screen, whatever the others show.
                let at = At { monitor: self.st.main, ..self.keyboard() };
                if let Some(id) = self.st.tasks_on(at.monitor).get(n).map(|t| t.id.clone()) {
                    self.act(if new { Act::NewWindow(id) } else { Act::App(id) }, at);
                }
            }
            Key::Space(n) => {
                let at = At { monitor: self.here(), ..self.keyboard() };
                self.act(Act::SpaceRun(n), at);
            }
            Key::VolumeUp => self.volume(2),
            Key::VolumeDown => self.volume(-2),
            Key::Mute => {
                let _ = self.to.audio.send(audio::Cmd::ToggleMute);
                self.st.sound.muted ^= true;
                self.volume_shown();
            }
            Key::Switch(back) => {
                if self.st.switch.is_empty() {
                    self.windows();
                    self.switch_all = self.st.wins.iter().map(|w| w.hwnd).collect();
                    self.st.switch = self.switch_all.clone();
                    self.st.selected = 0;
                    self.st.drafts.remove(&Field::Filter);
                    // A quick press switches at once, without showing anything.
                    self.after(Tick::Switcher, 90);
                }
                self.choose(if back { -1 } else { 1 });
            }
            Key::Native(k, shift) => self.native(VIRTUAL_KEY(k), shift),
            Key::SwitchKey(k) => self.switch_key(VIRTUAL_KEY(k)),
            Key::SwitchDone => {
                let to = self.st.switch.get(self.st.selected).copied();
                self.end_switch(to.is_none());
                if let Some(h) = to {
                    wins::activate(h);
                }
            }
            Key::Custom(action_id) => {
                use lumo_core::config::ShortcutCmd as C;
                let at = At { monitor: self.here(), ..self.keyboard() };
                match C::from_action_id(action_id) {
                    Some(C::MuteMic) => {
                        self.act(Act::ToggleMicMute, at);
                        let msg = if self.st.sound.mic_muted { tr("Mic muted") } else { tr("Mic unmuted") };
                        self.say(msg, "");
                    }
                    Some(C::Deafen) => {
                        if self.st.active_call().is_some() {
                            self.act(Act::ToggleCallMute, at);
                            let msg = if self.st.sound.call_muted { tr("Deafened") } else { tr("Undeafened") };
                            self.say(msg, "");
                        } else {
                            let _ = self.to.audio.send(audio::Cmd::ToggleMute);
                            self.st.sound.muted ^= true;
                            let msg = if self.st.sound.muted { tr("Deafened") } else { tr("Undeafened") };
                            self.say(msg, "");
                            self.volume_shown();
                        }
                    }
                    Some(C::MuteSystem) => {
                        let _ = self.to.audio.send(audio::Cmd::ToggleMute);
                        self.st.sound.muted ^= true;
                        self.volume_shown();
                    }
                    Some(C::VoiceToggle) => {
                        self.act(Act::VoiceTogglePower, at);
                        let msg = if self.st.cfg.voice.enabled { tr("Voice Mixer on") } else { tr("Voice Mixer off") };
                        self.say(msg, "");
                    }
                    Some(C::VoiceNextPreset) => {
                        let presets = &self.st.cfg.voice.presets;
                        if !presets.is_empty() {
                            let cur = presets.iter().position(|p| p.id == self.st.cfg.voice.active_preset).unwrap_or(0);
                            let next = &presets[(cur + 1) % presets.len()];
                            let (id, name) = (next.id.clone(), next.name.clone());
                            self.act(Act::VoiceSelectPreset(id), at);
                            self.say(&format!("{}: {name}", tr("Preset")), "");
                        }
                    }
                    Some(C::OpenVoice) => toggle(self, What::Voice, false),
                    Some(C::OpenVault) => toggle(self, What::Vault, false),
                    Some(C::OpenShelf) => toggle(self, What::Shelf, false),
                    None => {}
                }
            }
            Key::Captured(mods, vk) => {
                keys::CAPTURING.store(false, Relaxed);
                if let Some(cmd) = self.st.capturing_shortcut.take() {
                    if vk != 0 {
                        let binding = lumo_core::config::KeyBinding::new(mods, vk);
                        self.set(|c| c.keys.commands.set(cmd, binding));
                        self.sync_custom_shortcuts();
                    }
                    self.dirty |= topic::VIEW;
                }
            }
        }
    }
    /// What Windows does with Win and a letter. Only asked for when Windows did not get to see the keys.
    fn native(&mut self, k: VIRTUAL_KEY, shift: bool) {
        let program = match k {
            VK_L => return util::session::lock(),
            VK_UP | VK_DOWN => return wins::resize(wins::foreground(), k == VK_UP),
            VK_S if shift => {
                if self.st.cfg.capture.replace_win_shift_s {
                    return self.start_capture(lumo_core::config::CaptureMode::Region);
                }
                "ms-screenclip:"
            }
            VK_G => "ms-gamebar:",
            VK_I => "ms-settings:",
            VK_P => "DisplaySwitch.exe",
            VK_E => "explorer.exe",
            VK_R => {
                self.close(false);
                return util::thread("run", || {
                    taskbar::run_dialog();
                });
            }
            VK_D | VK_M => return self.show_desktop(),
            _ => return,
        };
        self.close(false);
        util::thread("open", move || {
            util::run(program, "", false);
        });
    }
    fn choose(&mut self, by: isize) {
        let n = self.st.switch.len();
        if n > 0 {
            self.st.selected = (self.st.selected as isize + by).rem_euclid(n as isize) as usize;
            self.st.switch_dir = by.signum() as i8;
            self.dirty |= topic::VIEW;
        }
    }
    pub fn open_switcher(&mut self) {
        if keys::SWITCHING.load(Relaxed) && !self.switch_all.is_empty() {
            self.open(What::Switcher, Some(self.here()), None);
        }
    }
    fn end_switch(&mut self, back: bool) {
        if self.panel() == Some(&What::Switcher) {
            self.close(back);
        } else {
            self.clear_switch();
        }
    }
    pub fn clear_switch(&mut self) {
        self.cancel(Tick::Switcher);
        keys::SWITCHING.store(false, Relaxed);
        self.st.switch.clear();
        self.switch_all.clear();
    }
    fn switch_key(&mut self, k: VIRTUAL_KEY) {
        let filter = !self.st.draft(Field::Filter).is_empty();
        match k {
            VK_ESCAPE => return self.end_switch(true),
            VK_LEFT => return self.choose(-1),
            VK_RIGHT => return self.choose(1),
            VK_UP | VK_DOWN => return self.go_switcher(if k == VK_UP { -1.0 } else { 1.0 }),
            VK_DELETE => {
                if let Some(h) = self.st.switch.get(self.st.selected).copied() {
                    wins::close(h);
                    self.st.wins.retain(|x| x.hwnd != h);
                    self.st.switch.retain(|x| *x != h);
                    self.switch_all.retain(|x| *x != h);
                    self.st.selected = self.st.selected.min(self.st.switch.len().saturating_sub(1));
                    self.dirty |= topic::ALL;
                }
                return;
            }
            VK_RETURN => return self.key(keys::Key::SwitchDone),
            VIRTUAL_KEY(0x31..=0x39) if !filter => {
                let i = (k.0 - VK_1.0) as usize;
                if i < self.st.switch.len() {
                    self.st.selected = i;
                    self.key(keys::Key::SwitchDone);
                }
                return;
            }
            VK_BACK => self.st.drafts.entry(Field::Filter).or_default().delete(Move::Left),
            _ => {
                let c = unsafe { char::from_u32(MapVirtualKeyW(k.0 as u32, MAPVK_VK_TO_CHAR) & 0xffff) };
                let Some(c) = c.filter(|c| c.is_alphanumeric() || *c == ' ') else { return };
                self.st.drafts.entry(Field::Filter).or_default().insert(&c.to_lowercase().to_string());
            }
        }
        self.filter_switcher();
    }
    /// Cycle Coverflow selection on Up/Down keys during Alt+Tab.
    fn go_switcher(&mut self, dy: f32) {
        self.choose(if dy < 0.0 { -1 } else { 1 });
    }
    fn filter_switcher(&mut self) {
        let q = self.st.draft(Field::Filter).trim().to_string();
        let st = &self.st;
        let fits = |h: &isize| {
            let Some(w) = st.wins.iter().find(|w| w.hwnd == *h) else { return false };
            let app = st.owner.get(h).map(|o| st.app_name(o)).unwrap_or_default();
            q.is_empty() || lumo_core::search::score(&q, &app).max(lumo_core::search::score(&q, &w.title)).is_some()
        };
        let v: Vec<isize> = self.switch_all.iter().filter(|h| fits(h)).copied().collect();
        self.st.switch = v;
        self.st.selected = 0;
        self.dirty |= topic::VIEW | topic::EDIT;
        if self.waiting(Tick::Switcher) {
            self.later(Tick::Switcher, 0);
        }
    }

    /// Put a panel that opened by itself under the user's control.
    fn keep_open(&mut self, h: isize) {
        self.soft = false;
        self.cancel(Tick::Unhover);
        if !self.run.hands_off {
            let front = wins::foreground();
            if !self.screens.iter().any(|s| s.input == front) {
                self.before = front;
            }
            win::focus(h);
        }
    }

    /// Whether `Ctrl+Z` should invoke Lumo's 4.5s Delete Undo instead of typing inside an active field.
    fn can_undo_shortcut(&self) -> bool {
        match self.st.field {
            None => true,
            // Search/filter boxes with no typed text still allow Ctrl+Z undo right after deleting a clip!
            Some(f @ (Field::Search | Field::Filter | Field::Clips | Field::SettingsSearch)) => self.st.draft(f).is_empty(),
            Some(_) => false,
        }
    }

    // Dragging from other programs.

    pub fn dragged(&mut self, h: isize, at: Option<(i32, i32)>) {
        let Some(n) = self.index(h) else { return };
        match at {
            Some((sx, sy)) => {
                self.last = (sx, sy);
                self.at_the_edge(n);
                let mon = self.screens[n].m.id;
                let (x, y) = self.screens[n].desktop_point(sx, sy);
                let hit = self.screens[n].hit(&self.st, x, y);
                let on_pill = matches!(hit, Some((Slot::Bar(Island::Pill), _)));
                let on_shelf = self.panel() == Some(&What::Shelf) && matches!(hit, Some((Slot::Pop | Slot::Bar(_), _)));
                if !self.st.drag_over_shelf {
                    self.st.drag_over_shelf = true;
                    self.revealed = Some(mon);
                    self.dirty |= topic::PILL | topic::VIEW;
                }
                if (on_pill || on_shelf) && self.shown.panel.is_none() {
                    if let Some(r) = self.screens[n].island(Island::Pill) {
                        self.open_soft(What::Shelf, mon, r);
                    }
                }
                self.cancel(Tick::Unhover);
            }
            None => {
                if self.st.drag_over_shelf {
                    self.st.drag_over_shelf = false;
                    self.dirty |= topic::PILL | topic::VIEW;
                }
                self.after(Tick::Unhover, 350);
            }
        }
    }
    pub fn dropped(&mut self, h: isize, files: Vec<String>, text: Option<String>) {
        let now = Instant::now();
        let was_drag = std::mem::replace(&mut self.st.drag_over_shelf, false);
        let mon = self.index(h).map(|n| self.screens[n].m.id).unwrap_or_else(|| self.here());
        let mut added = 0usize;
        if !files.is_empty() {
            let paths = files.into_iter().map(std::path::PathBuf::from).collect();
            added = self.st.shelf_add_paths(paths, now);
        } else if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
            added = self.st.shelf_add_text(t, now);
        }
        if added > 0 || !self.st.shelf.is_empty() {
            if let Some(s) = self.screen(mon) {
                s.absorb_pulse(Island::Pill, self.motion);
            }
            self.cancel(Tick::Unhover);
            self.open(What::Shelf, Some(mon), None);
        } else if was_drag {
            self.after(Tick::Unhover, 350);
        }
        self.dirty |= topic::PILL | topic::LISTS | topic::VIEW;
    }
    /// Asked for by a screen reader.
    pub fn asked(&mut self, h: isize, id: usize, what: Ask) {
        let Some((slot, place)) = crate::uia::decode(id) else { return };
        let Some(n) = self.index(h) else { return };
        let Some((s, r)) = self.screens[n].spot(slot, place).map(|(s, r)| (s.clone(), r)) else { return };
        match (what, &s.act) {
            (Ask::Focus, _) => self.focus_on(n, slot, place),
            (Ask::Value(v), Act::Slide(x)) => {
                self.slide_to(x, v);
                self.slide_end(x);
            }
            (Ask::Text(t), Act::Field(f)) => {
                self.set_field(Some(*f));
                self.st.drafts.insert(*f, TextBox::new(&t));
                self.dirty |= topic::EDIT;
                self.edited(*f);
            }
            _ => self.act(s.act, At { monitor: self.screens[n].m.id, slot, from: r, x: r.x, y: r.bottom() }),
        }
    }

    /// Beside the pointer, far enough for its shadow not to change the colour being picked.
    pub fn cursor_tip(&mut self, text: String, x: i32, y: i32) {
        let id = util::monitor_at(x, y);
        let Some(s) = self.screens.iter().find(|s| s.m.id == id) else { return };
        let (ux, uy) = s.point(x - s.m.x, y - s.m.y);
        let side = if ux + 180.0 > s.ctx.w { -90.0 } else { 90.0 };
        self.shown.picker = Some(Panel { what: What::Tip(text), monitor: id, from: rect(ux + side - 20.0, uy + 10.0, 40.0, 20.0), offset: (0.0, 0.0) });
        self.dirty |= topic::VIEW;
    }
}

fn first_tray<'a>(mut spots: impl Iterator<Item = (Place, &'a Act)>) -> Option<Place> {
    spots.find_map(|(p, a)| matches!(a, Act::Tray(_)).then_some(p))
}

/// What a key for a panel does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Open,
    Close,
    /// What is open is on another screen than the pointer.
    Move,
}
/// `open`: the panel that is open and its screen. `any`: the key closes every panel, not only its own.
pub(crate) fn answer(open: Option<(&What, isize)>, key: &What, here: isize, any: bool) -> Answer {
    match open {
        Some((w, _)) if !any && w != key => Answer::Open,
        Some((_, screen)) if screen == here => Answer::Close,
        Some(_) => Answer::Move,
        None => Answer::Open,
    }
}

fn pointer_moved(origin: &mut Option<(i32, i32)>, at: (i32, i32)) -> bool {
    match *origin {
        Some(start) if (at.0 - start.0).abs().max((at.1 - start.1).abs()) <= 4 => false,
        Some(_) => {
            *origin = None;
            true
        }
        None => true,
    }
}

/// Pure drop target resolver for Start menu drag-to-reorder / drag-to-stack / pull-out-of-group.
/// `scrolled_pos` is `(local.x, local.y + body_scroll)` matching `tiles` rects; `viewport_pos` is
/// un-scrolled panel-local `(local.x, local.y)` matching `group_rect`.
pub(crate) fn resolve_start_drop(
    app_id: &str,
    from_group: Option<&str>,
    scrolled_pos: (f32, f32),
    viewport_pos: (f32, f32),
    tiles: &[(String, bool, Rect)],
    group_rect: Option<Rect>,
) -> Option<StartDrop> {
    if let Some(gid) = from_group {
        return group_rect
            .is_some_and(|gr| !gr.contains(viewport_pos.0, viewport_pos.1))
            .then(|| StartDrop::PullOutOfGroup(gid.to_string()));
    }
    for (idx, (tid, is_group, r)) in tiles.iter().enumerate() {
        if r.contains(scrolled_pos.0, scrolled_pos.1) {
            if !*is_group && tid == app_id {
                return Some(StartDrop::Reorder(idx));
            }
            let rel = ((scrolled_pos.0 - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
            // Center ~55% (`0.225..=0.775`) stacks onto the tile (create/join group); outer edges reorder.
            return if (0.225..=0.775).contains(&rel) {
                Some(StartDrop::StackOn(idx))
            } else if rel < 0.225 {
                Some(StartDrop::Reorder(idx))
            } else {
                Some(StartDrop::Reorder((idx + 1).min(tiles.len())))
            };
        }
    }
    if tiles.is_empty() {
        return None;
    }
    let best = tiles
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = (a.2.cx() - scrolled_pos.0).hypot(a.2.cy() - scrolled_pos.1);
            let db = (b.2.cx() - scrolled_pos.0).hypot(b.2.cy() - scrolled_pos.1);
            da.total_cmp(&db)
        })
        .map(|(i, _)| i)
        .unwrap_or(0);
    Some(StartDrop::Reorder(best))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_b_skips_controls_and_hidden_icons() {
        let controls = [(Place::Chrome(0), &Act::Wifi(true))];
        assert_eq!(first_tray(controls.into_iter()), None);
        let icons = [(Place::Chrome(1), &Act::Tray(3)), (Place::Chrome(2), &Act::Tray(6))];
        assert_eq!(first_tray(controls.into_iter().chain(icons)), Some(Place::Chrome(1)));
    }

    #[test]
    fn a_key_opens_its_panel_where_the_pointer_is() {
        let (start, home, clips) = (What::Start, What::Home, What::Clips);
        assert_eq!(answer(None, &start, 1, true), Answer::Open);
        assert_eq!(answer(Some((&start, 1)), &start, 1, true), Answer::Close);
        assert_eq!(answer(Some((&start, 1)), &start, 2, true), Answer::Move);
        // The Windows key closes whatever is open, but only on its own screen.
        assert_eq!(answer(Some((&home, 1)), &start, 1, true), Answer::Close);
        assert_eq!(answer(Some((&home, 1)), &start, 2, true), Answer::Move);
        assert_eq!(answer(Some((&start, 1)), &clips, 1, false), Answer::Open);
        assert_eq!(answer(Some((&clips, 1)), &clips, 2, false), Answer::Move);
    }

    #[test]
    fn switcher_ignores_still_cursor_until_it_moves() {
        let mut origin = Some((500, 300));
        assert!(!pointer_moved(&mut origin, (500, 300)));
        assert!(!pointer_moved(&mut origin, (504, 297)));
        assert_eq!(origin, Some((500, 300)));
        assert!(pointer_moved(&mut origin, (505, 300)));
        assert_eq!(origin, None);
        assert!(pointer_moved(&mut origin, (500, 300)));
    }

    #[test]
    fn start_drag_resolves_stack_reorder_and_pull_out_with_scroll() {
        let tiles = vec![
            ("app-a".into(), false, rect(16.0, 100.0, 88.0, 88.0)),
            ("app-b".into(), false, rect(104.0, 100.0, 88.0, 88.0)),
            ("grp-1".into(), true, rect(192.0, 100.0, 88.0, 88.0)),
        ];
        // Center 55% of app-b stacks onto app-b.
        assert_eq!(resolve_start_drop("app-a", None, (148.0, 144.0), (148.0, 144.0), &tiles, None), Some(StartDrop::StackOn(1)));
        // Center of group tile stacks into group.
        assert_eq!(resolve_start_drop("app-a", None, (236.0, 144.0), (236.0, 144.0), &tiles, None), Some(StartDrop::StackOn(2)));
        // Left outer edge of app-b reorders before app-b; right outer edge reorders after app-b.
        assert_eq!(resolve_start_drop("app-a", None, (112.0, 144.0), (112.0, 144.0), &tiles, None), Some(StartDrop::Reorder(1)));
        assert_eq!(resolve_start_drop("app-a", None, (186.0, 144.0), (186.0, 144.0), &tiles, None), Some(StartDrop::Reorder(2)));
        // Pulling an app outside the open group box yields PullOutOfGroup.
        let grp_box = Some(rect(16.0, 72.0, 524.0, 132.0));
        assert_eq!(resolve_start_drop("app-a", Some("grp-1"), (100.0, 120.0), (100.0, 120.0), &[], grp_box), None);
        assert_eq!(
            resolve_start_drop("app-a", Some("grp-1"), (100.0, 260.0), (100.0, 260.0), &[], grp_box),
            Some(StartDrop::PullOutOfGroup("grp-1".into()))
        );
    }
}
