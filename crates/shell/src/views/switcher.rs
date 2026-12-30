//! Alt+Tab: Smooth perspective coverflow carousel of live windows, filtered by typing.
use crate::state::*;
use crate::ui::*;
use smooth_compose::Thumb;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};

const PAD: f32 = 18.0;
#[cfg(test)]
const HEAD: f32 = 32.0;
const LABEL_H: f32 = 58.0;

/// Columns and tile size for `n` windows on this screen (retained for layout geometry tests).
#[cfg(test)]
fn grid(n: usize, ctx: Ctx) -> (usize, f32, f32) {
    let n = n.max(1);
    let room = (ctx.w * 0.86 - 2.0 * PAD, ctx.h * 0.74 - 2.0 * PAD);
    let tile = |cols: usize| (room.0 / cols as f32).min(330.0).min((room.1 / n.div_ceil(cols) as f32 - HEAD) * 1.6);
    let most = (1..=n.min(9)).map(tile).fold(0.0, f32::max);
    let shape = |cols: usize| {
        let rows = n.div_ceil(cols);
        let wide = cols as f32 * most / (rows as f32 * (most / 1.6 + HEAD));
        (wide / 2.2).ln().abs() + 0.3 * (cols * rows - n) as f32
    };
    let cols = (1..=n.min(9)).filter(|c| tile(*c) > most - 0.5).min_by(|a, b| shape(*a).total_cmp(&shape(*b))).unwrap_or(1);
    (cols, most, most / 1.6 + HEAD)
}

#[cfg(test)]
fn cell(i: usize, n: usize, cols: usize) -> (f32, f32) {
    let row = i / cols;
    let free = cols - (n - row * cols).min(cols);
    ((i % cols) as f32 + free as f32 / 2.0, row as f32)
}

/// Center card dimensions scaled to the current monitor.
fn center_card(ctx: Ctx) -> (f32, f32) {
    let w = (ctx.w * 0.24).clamp(280.0, 420.0).round();
    let h = (w / 1.6).round();
    (w, h)
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let n = st.switch.len();
    let filter = if st.draft(Field::Filter).is_empty() { 0.0 } else { 42.0 };
    if n == 0 {
        return (380.0, 140.0 + filter);
    }
    let (cw, ch) = center_card(ctx);
    let wings = match n {
        1 => 0.0,
        2 => cw * 0.62,
        3 => cw * 1.18,
        _ => cw * 1.64,
    };
    let w = (cw + wings + 2.0 * PAD).min(ctx.w * 0.88).max(320.0);
    let h = (ch + LABEL_H + 2.0 * PAD + filter).min(ctx.h * 0.72);
    (w, h)
}

/// Relative coverflow slot for window `i` around `selected` (wraps cleanly in a ring).
fn rel_offset(i: usize, sel: usize, n: usize) -> i32 {
    if n <= 1 {
        return 0;
    }
    let d = i as i32 - sel as i32;
    let half = (n as i32) / 2;
    if d > half {
        d - n as i32
    } else if d < -half {
        d + n as i32
    } else {
        d
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    if !st.draft(Field::Filter).is_empty() {
        let mut f = a.cut_top(34.0);
        a.cut_top(8.0);
        ui.p.fill(f, 12.0, c.card);
        ui.p.icon(g::SEARCH, f.cut_left(30.0), 14.0, c.dim);
        ui.edit(f, Field::Filter, "", 14.0);
    }
    let n = st.switch.len();
    if n == 0 {
        return ui.empty(a, g::WINDOW, tr("No windows"), if st.draft(Field::Filter).is_empty() { "" } else { tr("Nothing matches") });
    }
    let sel = st.selected.min(n - 1);
    let label_area = a.cut_bottom(LABEL_H);
    let (_, ch) = center_card(ui.ctx);
    let ch = ch.min(a.h - 4.0);
    let cw = (ch * 1.6).min(a.w - 8.0);

    // Order cards back-to-front (furthest from selected first, selected LAST on top) so overlapping
    // live DWM thumbnails and painted cards layer with authentic coverflow depth.
    let mut order: Vec<(usize, i32)> = (0..n).map(|i| (i, rel_offset(i, sel, n))).filter(|(_, d)| d.abs() <= 2).collect();
    order.sort_by_key(|(_, d)| std::cmp::Reverse(d.abs()));

    let step_1 = (cw * 0.56).min(((a.w - cw * 0.82) * 0.5).max(0.0));
    let step_2 = (cw * 0.90).min(((a.w - cw * 0.66) * 0.5).max(step_1));

    let slot_rect = |d: i32| -> (f32, Rect) {
        let (scale, raw_dx) = match d {
            0 => (1.0, 0.0),
            -1 => (0.82, -step_1),
            1 => (0.82, step_1),
            -2 => (0.66, -step_2),
            _ => (0.66, step_2),
        };
        let w = (cw * scale).round();
        let h = (ch * scale).round();
        let max_dx = ((a.w - w) * 0.5).max(0.0);
        let dx = raw_dx.clamp(-max_dx, max_dx);
        (scale, rect((a.cx() + dx - w / 2.0).round(), (a.cy() - h / 2.0).round(), w, h))
    };

    // Occlusion boundaries: flanking DWM thumbnails are clipped strictly outside the front card's
    // border and selection ring so the center blue outline is never sliced on the left or right.
    let center_outer = slot_rect(0).1.inset(-3.5, -3.5);
    let has_m1 = order.iter().any(|(_, d)| *d == -1);
    let has_p1 = order.iter().any(|(_, d)| *d == 1);
    let left1_edge = if has_m1 { (slot_rect(-1).1.x - 1.5).min(center_outer.x) } else { center_outer.x };
    let right1_edge = if has_p1 { (slot_rect(1).1.right() + 1.5).max(center_outer.right()) } else { center_outer.right() };

    for (i, d) in order {
        let hwnd = st.switch[i];
        let Some(win) = st.wins.iter().find(|x| x.hwnd == hwnd) else { continue };
        let id = st.owner.get(&hwnd).cloned().unwrap_or_default();
        let (scale, r) = slot_rect(d);
        let on = d == 0;
        let radius = if on { 15.0 } else { 12.0 };

        // Theme-aware matte card backing with clean depth shading (zero glossy borders).
        let card_bg = if c.dark {
            if on { c.card } else { c.well }
        } else if on {
            c.raised
        } else {
            c.card
        };
        ui.p.fill(r, radius, card_bg);
        if c.outline || !c.dark {
            ui.p.stroke(r, radius, 1.0, c.line);
        }

        if on {
            ui.out.ring = Some((r.inset(-1.5, -1.5), radius + 1.5));
        }
        let s = ui.spot(r, &win.title, radius, Act::Window(hwnd));
        s.role = Role::Radio(on);
        s.glow = None;

        let shot = r.inset(3.0, 3.0);
        let clip = match d {
            0 => None,
            -1 => Some(rect(shot.x, shot.y, (center_outer.x - shot.x).max(0.0), shot.h)),
            1 => {
                let x = center_outer.right().max(shot.x);
                Some(rect(x, shot.y, (shot.right() - x).max(0.0), shot.h))
            }
            -2 => Some(rect(shot.x, shot.y, (left1_edge - shot.x).max(0.0), shot.h)),
            _ => {
                let x = right1_edge.max(shot.x);
                Some(rect(x, shot.y, (shot.right() - x).max(0.0), shot.h))
            }
        };
        if win.minimized {
            if let Some(cl) = clip {
                ui.p.clip(cl);
            }
            ui.picture(&IconRef::App(id), shot.center(46.0 * scale, 46.0 * scale));
            if clip.is_some() {
                ui.p.unclip();
            }
        }
        ui.out.thumbs.push(Thumb { source: hwnd, at: shot, clip, radius: (radius - 3.0).max(6.0), src_crop: None, cover: false });
    }

    // Smooth floating centered pill badge below the carousel + pagination dots.
    if let Some(win) = st.wins.iter().find(|x| x.hwnd == st.switch[sel]) {
        let id = st.owner.get(&win.hwnd).cloned().unwrap_or_default();
        let name = if win.title.is_empty() { st.app_name(&id) } else { win.title.clone() };
        let tw = ui.p.measure(&name, 13.0, 600).min(280.0);
        let pill_w = (tw + 46.0).clamp(110.0, label_area.w);
        let pill = rect(label_area.cx() - pill_w / 2.0, label_area.y + 8.0, pill_w, 32.0);
        let pill_r = match c.pack {
            smooth_core::color::Pack::Graphite | smooth_core::color::Pack::Ink => c.control_radius,
            _ => 16.0,
        };
        ui.p.fill(pill, pill_r, c.card);
        if c.pack == smooth_core::color::Pack::Ink {
            ui.p.stroke(pill, pill_r, 1.0, c.line);
        }
        let mut p = pill.inset(10.0, 0.0);
        ui.picture(&IconRef::App(id), p.cut_left(18.0).center(17.0, 17.0));
        p.cut_left(8.0);
        ui.text(&name, p, 13.0, 600, c.text);

        // Pagination dots below badge (active dot is an elongated bright pill).
        let shown_dots = n.min(9);
        let active_dot = sel % shown_dots;
        let total_w = (shown_dots.saturating_sub(1) as f32) * 10.0 + 18.0;
        let mut dx = label_area.cx() - total_w / 2.0;
        let dy = pill.bottom() + 9.0;
        for i in 0..shown_dots {
            let on = i == active_dot;
            let dw = if on { 16.0 } else { 5.0 };
            ui.p.fill(rect(dx, dy - 2.5, dw, 5.0), 2.5, if on { c.accent } else { c.track });
            dx += dw + 5.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimized_windows_have_a_picture_too() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        for (hwnd, minimized) in [(1, false), (2, true)] {
            st.wins.push(smooth_platform::wins::Win { hwnd, title: "Files".into(), aumid: String::new(), exe: String::new(), pid: 1, minimized, monitor: 0 });
            st.switch.push(hwnd);
        }
        let ctx = Ctx { apps: 0, monitor: 0, w: 1920.0, h: 1080.0 };
        let (w, h) = size(&st, ctx);
        let mut shown = vec![];
        let gfx = smooth_compose::Gfx::new().unwrap();
        gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, w, h), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                shown = ui.out.thumbs.iter().map(|t| t.source).collect();
            })
        })
        .unwrap();
        assert_eq!(shown.len(), 2);
        assert!(shown.contains(&1) && shown.contains(&2));
        // Selected window (index 0 -> hwnd 1) is last so it layers on top of its neighbour.
        assert_eq!(shown.last(), Some(&1));

        // Coverflow fits within panel bounds even on narrow portrait monitors with 8 windows.
        for (mw, mh) in [(1920.0, 1080.0), (1366.0, 768.0), (540.0, 960.0)] {
            let mut st = State::new(Default::default(), look);
            for hwnd in 1..=8 {
                st.wins.push(smooth_platform::wins::Win { hwnd, title: format!("Win {hwnd}"), aumid: String::new(), exe: String::new(), pid: 1, minimized: false, monitor: 0 });
                st.switch.push(hwnd);
            }
            st.selected = 3;
            let ctx = Ctx { apps: 0, monitor: 0, w: mw, h: mh };
            let (pw, ph) = size(&st, ctx);
            let mut thumbs = vec![];
            let mut ring = None;
            assert!(pw <= mw && ph <= mh, "{pw}x{ph} on {mw}x{mh}");
            gfx.offscreen(pw.ceil() as u32, ph.ceil() as u32, 1.0, |p| {
                p.inner(rect(0.0, 0.0, pw, ph), |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    draw(&mut ui);
                    thumbs = ui.out.thumbs;
                    ring = ui.out.ring;
                })
            })
            .unwrap();
            assert_eq!(thumbs.len(), 5, "shows up to 5 coverflow cards");
            assert_eq!(thumbs.last().map(|t| t.source), Some(4), "selected window renders last (on top)");
            assert!(thumbs.last().unwrap().clip.is_none(), "selected center card is never clipped");
            assert_eq!(thumbs.last().unwrap().radius, 12.0, "center thumbnail matches outer 15px card border concentrically");
            let ring_r = ring.expect("selected card has a selection ring").0;
            for t in &thumbs[..thumbs.len() - 1] {
                assert_eq!(t.radius, 9.0, "flanking thumbnail matches outer 12px card border concentrically");
                let clip = t.clip.expect("flanking cards are occlusion-clipped");
                // Flanking thumbnail clip must never intersect the center selection ring.
                let overlap_x = clip.right() > ring_r.x + 0.1 && clip.x < ring_r.right() - 0.1;
                assert!(!overlap_x || clip.w <= 0.1, "flanking clip {clip:?} overlaps center ring {ring_r:?}");
            }
            for t in thumbs {
                let r = t.at;
                assert!(r.x >= 0.0 && r.right() <= pw + 0.5 && r.y >= 0.0 && r.bottom() <= ph + 0.5, "{r:?} inside {pw}x{ph}");
            }
        }
    }

    #[test]
    fn any_number_of_windows_fits_the_screen() {
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (1080.0, 1920.0), (2560.0, 1440.0)] {
            let ctx = Ctx { apps: 0, monitor: 0, w, h };
            for n in 1..60 {
                let (cols, tw, th) = grid(n, ctx);
                assert!(cols as f32 * tw + 2.0 * PAD <= w && n.div_ceil(cols) as f32 * th + 2.0 * PAD <= h * 0.8, "{n} on {w}x{h}");
                assert!(tw > 40.0, "{n} on {w}x{h}: {tw}");
            }
        }
    }

    #[test]
    fn a_short_last_row_stands_in_the_middle() {
        let cells = |n, cols| (0..n).map(|i| cell(i, n, cols)).collect::<Vec<_>>();
        assert_eq!(cells(5, 3), [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (0.5, 1.0), (1.5, 1.0)]);
        assert_eq!(cells(4, 2), [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]);
        assert_eq!(cells(1, 1), [(0.0, 0.0)]);
    }

    #[test]
    fn wide_rather_than_tall() {
        let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        let cols = |n| grid(n, ctx).0;
        assert_eq!((cols(1), cols(2), cols(3), cols(4)), (1, 2, 3, 2));
        assert_eq!((cols(5), cols(6), cols(7), cols(8), cols(9)), (3, 3, 4, 4, 3));
    }
}
