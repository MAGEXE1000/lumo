//! Where the islands of one screen go.
use crate::state::State;
use crate::ui::Ctx;
use crate::views::bar;
use lumo_compose::painter::Shared;
use lumo_core::config::{Edge, FloatEdge, Island, LiveFloatPos, NotifyAnchor};
use lumo_core::layout::{fit_apps, grow, row, Item, Placed};
use lumo_core::{rect, Rect};
use std::cmp::Ordering;

pub const MARGIN: f32 = 8.0;

pub fn gap(st: &State) -> f32 {
    st.cfg.bar.gap
}

/// The strip kept free for the bar.
pub fn strip(st: &State) -> f32 {
    bar::height(st) + MARGIN * 2.0 - 4.0
}

/// Effective island order for this frame: preserves `Island::Activity`'s exact saved position in
/// `cfg.bar.order` when present (so dragging the Live Activity island persists across restarts),
/// or inserts it right after `Island::Pill` for older configs that omit `activity` from `order`.
pub fn effective_order(st: &State, grown: Option<(Island, (f32, f32))>) -> Vec<Island> {
    let active = st.has_activity_pill() || grown.is_some_and(|(i, _)| i == Island::Activity);
    let mut order: Vec<Island> = if st.cfg.bar.order.contains(&Island::Activity) {
        if active {
            st.cfg.bar.order.clone()
        } else {
            st.cfg.bar.order.iter().copied().filter(|i| *i != Island::Activity).collect()
        }
    } else {
        let mut order: Vec<Island> = st.cfg.bar.order.clone();
        if active {
            let at = order.iter().position(|i| *i == Island::Pill).map_or(order.len(), |k| k + 1);
            order.insert(at, Island::Activity);
        }
        order
    };
    // Dedicated animated AI Island: show when `cfg.ai.show_island` is enabled and any AI account
    // or local agent is active (or when `What::Ai` / `What::Widget(Island::Ai)` is grown).
    let show_ai = st.has_ai_island() || grown.is_some_and(|(i, _)| i == Island::Ai);
    if !order.contains(&Island::Ai) && show_ai {
        let at = order
            .iter()
            .position(|i| *i == Island::Activity)
            .or_else(|| order.iter().position(|i| *i == Island::Pill))
            .map_or(order.len(), |k| k + 1);
        order.insert(at, Island::Ai);
    } else if order.contains(&Island::Ai) && !st.cfg.ai.show_island && grown.is_none_or(|(i, _)| i != Island::Ai) {
        order.retain(|i| *i != Island::Ai);
    }
    order
}

/// Places in units of the interface, on a screen of `w`×`h` such units. Fills in `ctx.apps`
/// and sets `st.compact_activity` when a panel is open or horizontal room is tight so `Island::Apps`
/// is NEVER evicted by a long Media title or an open Start menu.
/// Supports split Top + Bottom per-island placement (`cfg.bar.island_edges`) simultaneously!
/// `grown`: an island that has turned into a panel of that size; the others make room for it.
pub fn islands(st: &State, sh: &Shared, ctx: &mut Ctx, grown: Option<(Island, (f32, f32))>) -> Vec<(Island, Rect)> {
    let order = effective_order(st, grown);
    if !st.cfg.bar.has_split_edges() {
        return islands_row(st, sh, ctx, &order, st.cfg.bar.edge, grown);
    }
    let top_order: Vec<Island> = order.iter().copied().filter(|&i| st.cfg.bar.edge_for(i) == Edge::Top).collect();
    let bot_order: Vec<Island> = order.iter().copied().filter(|&i| st.cfg.bar.edge_for(i) == Edge::Bottom).collect();
    let mut out = Vec::with_capacity(order.len());
    if !top_order.is_empty() {
        let g = grown.filter(|(i, _)| top_order.contains(i));
        out.extend(islands_row(st, sh, ctx, &top_order, Edge::Top, g));
    }
    if !bot_order.is_empty() {
        let g = grown.filter(|(i, _)| bot_order.contains(i));
        out.extend(islands_row(st, sh, ctx, &bot_order, Edge::Bottom, g));
    }
    out
}

fn islands_row(st: &State, sh: &Shared, ctx: &mut Ctx, order: &[Island], edge: Edge, grown: Option<(Island, (f32, f32))>) -> Vec<(Island, Rect)> {
    if order.is_empty() {
        return Vec::new();
    }
    let gap = gap(st);
    let mid = order.iter().position(|i| *i == Island::Pill).unwrap_or(order.len() / 2);

    let measure_items = |compact: bool| -> Vec<Item<Island>> {
        st.compact_activity.set(compact);
        let mut items: Vec<_> = order
            .iter()
            .map(|i| Item { kind: *i, w: if *i == Island::Apps { 0.0 } else { bar::size(st, sh, *ctx, *i).0 } })
            .collect();
        // Keep the user's position in the order even when all favourite apps are closed; drop empty dynamic pills.
        items.retain(|i| !matches!(i.kind, Island::Tray | Island::Activity) || i.w > 0.0 || grown.is_some_and(|(g, _)| g == i.kind));
        items
    };

    // Compact `Island::Activity` when another panel is expanded on a non-ultrawide screen, or when
    // the resting row would crowd `Island::Apps` below 4 app slots.
    let panel_other_than_activity = grown.is_some_and(|(g, _)| g != Island::Activity);
    let compact = panel_other_than_activity && ctx.w < 1600.0;
    let mut items = measure_items(compact);
    if !compact && items.iter().any(|i| i.kind == Island::Activity) && items.iter().any(|i| i.kind == Island::Apps) {
        let n = bar::app_bar_slot_count(st, ctx.monitor);
        let others: f32 = items.iter().filter(|i| i.kind != Island::Apps).map(|i| i.w + gap).sum();
        let room = ctx.w - MARGIN * 2.0 - others;
        let fit = fit_apps(n, bar::slot(st), bar::apps_fixed(st), room);
        if fit < n.min(6) || room < bar::apps_fixed(st) + bar::slot(st) * 4.0 {
            items = measure_items(true);
        }
    }

    // The apps take what the others leave (and when a panel is grown, reserve its grown width so
    // `Island::Apps` smoothly trims trailing app slots instead of getting evicted!).
    let has_apps = items.iter().any(|i| i.kind == Island::Apps);
    if has_apps {
        let n = bar::app_bar_slot_count(st, ctx.monitor);
        loop {
            let others: f32 = items
                .iter()
                .filter(|i| i.kind != Island::Apps)
                .map(|i| {
                    let w = match grown {
                        Some((g, s)) if g == i.kind => s.0.max(i.w),
                        _ => i.w,
                    };
                    w + gap
                })
                .sum();
            let (least, room) = (bar::apps_fixed(st), ctx.w - MARGIN * 2.0 - others);
            ctx.apps = fit_apps(n, bar::slot(st), least, room);
            if ctx.apps >= n.min(4) && room >= least {
                break;
            }
            // If a panel is open and room is tight, keep `Island::Apps` trimmed down to what fits
            // beside the grown panel instead of dropping core islands unnecessarily.
            if grown.is_some() && room >= least {
                break;
            }
            // Too tight: apps matter more than optional widgets, and those furthest from the middle go first.
            let far = |i: &Item<Island>| order.iter().position(|o| *o == i.kind).unwrap_or(mid).abs_diff(mid);
            let is_core = |k: Island| matches!(k, Island::Pill | Island::Activity | Island::Clock | Island::Apps | Island::Status);
            let out = items
                .iter()
                .filter(|i| !is_core(i.kind) && grown.is_none_or(|(g, _)| g != i.kind))
                .max_by_key(|i| far(i))
                .or_else(|| {
                    items
                        .iter()
                        .filter(|i| i.kind != Island::Apps && grown.is_none_or(|(g, _)| g != i.kind))
                        .max_by_key(|i| far(i))
                })
                .map(|i| i.kind);
            let Some(out) = out else { break };
            items.retain(|i| i.kind != out);
        }
    }
    for i in items.iter_mut().filter(|i| i.kind == Island::Apps) {
        i.w = bar::size(st, sh, *ctx, Island::Apps).0;
    }
    // At the end of the row, the button for the desktop goes to the corner, where Windows has its own. The rest stays in the middle.
    let corner = items.pop_if(|i| i.kind == Island::ShowDesktop).map(|i| Placed { kind: i.kind, x: (ctx.w - MARGIN - i.w).floor(), w: i.w });
    let mut placed = row(&items, ctx.w, gap);
    let corner = corner.filter(|c| {
        let room = placed.last().is_none_or(|p| p.x + p.w + gap <= c.x);
        if !room {
            items.push(Item { kind: c.kind, w: c.w });
            placed = row(&items, ctx.w, gap);
        }
        room
    });
    if let Some((i, s)) = grown {
        // A panel stays over its island, and one from the side opens away from the pill.
        let at = order.iter().position(|o| *o == i).unwrap_or(mid);
        let hold = match at.cmp(&mid) {
            Ordering::Less => 1.0,
            Ordering::Equal => 0.5,
            Ordering::Greater => 0.0,
        };
        placed = grow(&placed, i, s.0, hold, ctx.w, gap, MARGIN);
        // Final hard guarantee: if `Island::Apps` was still squeezed out on a very tight screen,
        // shrink `ctx.apps` to fit left of the expanded panel so `Apps` NEVER disappears!
        if has_apps && !placed.iter().any(|p| p.kind == Island::Apps) {
            let max_left = (ctx.w - MARGIN * 2.0 - s.0 - gap).max(0.0);
            if max_left >= bar::apps_fixed(st) {
                let n = bar::app_bar_slot_count(st, ctx.monitor);
                ctx.apps = fit_apps(n, bar::slot(st), bar::apps_fixed(st), max_left);
                let apps_w = bar::size(st, sh, *ctx, Island::Apps).0;
                for it in items.iter_mut().filter(|it| it.kind == Island::Apps) {
                    it.w = apps_w;
                }
                placed = grow(&row(&items, ctx.w, gap), i, s.0, hold, ctx.w, gap, MARGIN);
            }
        }
    }
    // Like everything next to a panel, it leaves when there is no room for both.
    placed.extend(corner.filter(|c| placed.last().is_none_or(|p| p.x + p.w + gap <= c.x)));
    let bottom = edge == Edge::Bottom;
    let bh = bar::height(st);
    let line = if bottom { ctx.h - MARGIN - bh / 2.0 } else { MARGIN + bh / 2.0 };
    let place = |p: Placed<Island>| {
        let h = match grown {
            Some((i, s)) if i == p.kind => s.1,
            _ if p.kind == Island::Pill => bar::pill_height(st),
            _ => bh,
        };
        // Smooth `-5 DIP` raised float when a live 2FA/OTP code is active on `Island::Pill`,
        // keeping hit-testing pixel-exact on the Copy button and springing smoothly on `motion.notify()`.
        let otp_lift = if p.kind == Island::Pill && grown.is_none() && st.pill() == crate::state::Pill::Code {
            if bottom { -5.0 } else { 5.0 }
        } else {
            0.0
        };
        // Panels grow away from the edge.
        (p.kind, rect(p.x, (if bottom { line + bh / 2.0 - h } else { line - bh / 2.0 }) + otp_lift, p.w, h))
    };
    placed.into_iter().map(place).collect()
}

/// Resolve which screen edge (`Top` or `Bottom`) an anchor rect belongs to (respects split bars).
pub fn edge_for_rect(st: &State, ctx: Ctx, from: Rect) -> Edge {
    if st.cfg.bar.has_split_edges() {
        if from.cy() < ctx.h * 0.5 { Edge::Top } else { Edge::Bottom }
    } else {
        st.cfg.bar.edge
    }
}

/// Keep the whole row clear, even when a notification makes the pill taller.
pub fn popover(st: &State, ctx: Ctx, from: Rect, size: (f32, f32)) -> Rect {
    let gap = if st.cfg.bar.magnify { 16.0 } else { 10.0 };
    let inset = MARGIN + bar::pill_height(st) + gap;
    let w = size.0.min((ctx.w - 2.0 * MARGIN).max(1.0));
    let h = size.1.min((ctx.h - inset - MARGIN).max(1.0));
    let x = (from.cx() - w / 2.0).clamp(MARGIN, (ctx.w - w - MARGIN).max(MARGIN));
    let y = if edge_for_rect(st, ctx, from) == Edge::Bottom { ctx.h - inset - h } else { inset };
    rect(x, y, w, h)
}

/// A panel of size `s` that floats next to `from`, away from the edge, clamped inside `[MARGIN, max]`
/// (flipping below/above `from` if the preferred side would clip the screen).
pub fn above(st: &State, ctx: Ctx, from: Rect, s: (f32, f32), gap: f32) -> Rect {
    let pad = MARGIN.max(6.0);
    let x = (from.cx() - s.0 / 2.0).clamp(MARGIN, (ctx.w - s.0 - MARGIN).max(MARGIN));
    let bh = bar::height(st);
    let bottom = ctx.h - MARGIN - bh;
    let max_y = (ctx.h - s.1 - pad).max(pad);
    let y = if edge_for_rect(st, ctx, from) == Edge::Bottom {
        let try_above = from.y.min(bottom + 3.0) - gap - s.1;
        if try_above < pad {
            (from.bottom() + gap).clamp(pad, max_y)
        } else {
            try_above.clamp(pad, max_y)
        }
    } else {
        let try_below = from.bottom().max(MARGIN + bh - 3.0) + gap;
        if try_below + s.1 > ctx.h - pad {
            (from.y - gap - s.1).clamp(pad, max_y)
        } else {
            try_below.clamp(pad, max_y)
        }
    };
    rect(x, y, s.0, s.1)
}
/// A menu at a point: beside the pointer, or next to the bar, never off the screen.
pub fn at(st: &State, ctx: Ctx, x: f32, y: f32, s: (f32, f32)) -> Rect {
    let strip = strip(st);
    let has_top = st.cfg.bar.edge == Edge::Top || st.cfg.bar.has_split_edges();
    let has_bottom = st.cfg.bar.edge == Edge::Bottom || st.cfg.bar.has_split_edges();
    if has_bottom && y > ctx.h - strip {
        return above(st, ctx, rect(x, ctx.h - strip, 0.0, 0.0), s, 4.0);
    }
    if has_top && y < strip {
        return above(st, ctx, rect(x, strip, 0.0, 0.0), s, 4.0);
    }
    let top = if y + s.1 > ctx.h - MARGIN { y - s.1 } else { y };
    rect(x.clamp(MARGIN, (ctx.w - s.0 - MARGIN).max(MARGIN)), top.clamp(MARGIN, (ctx.h - s.1 - MARGIN).max(MARGIN)), s.0, s.1)
}
pub fn middle(ctx: Ctx, s: (f32, f32)) -> Rect {
    rect(((ctx.w - s.0) / 2.0).round(), ((ctx.h - s.1) / 2.0 - 12.0).max(MARGIN).round(), s.0, s.1)
}
/// Position centered Start & Search horizontally centered right above the bottom floating bar
/// (or right below the top bar when `cfg.bar.edge == Edge::Top`), never covering the bar or blocking the screen center.
pub fn center_start(st: &State, ctx: Ctx, s: (f32, f32)) -> Rect {
    let gap = 12.0;
    let bh = bar::height(st);
    let clearance = MARGIN + bh + gap;
    let w = s.0.min((ctx.w - 2.0 * MARGIN).max(1.0));
    let h = s.1.min((ctx.h - clearance - MARGIN).max(120.0));
    let x = ((ctx.w - w) * 0.5).clamp(MARGIN, (ctx.w - w - MARGIN).max(MARGIN)).round();
    let y = match st.cfg.bar.edge {
        Edge::Bottom => (ctx.h - clearance - h).clamp(MARGIN, (ctx.h - h - MARGIN).max(MARGIN)).round(),
        Edge::Top => clearance.clamp(MARGIN, (ctx.h - h - MARGIN).max(MARGIN)).round(),
    };
    rect(x, y, w, h)
}

/// Clamp a dragged panel rectangle safely inside the monitor bounds.
pub fn clamp_rect(ctx: Ctx, r: Rect, offset: (f32, f32)) -> Rect {
    let x = (r.x + offset.0).clamp(MARGIN, (ctx.w - r.w - MARGIN).max(MARGIN)).round();
    let y = (r.y + offset.1).clamp(MARGIN, (ctx.h - r.h - MARGIN).max(MARGIN)).round();
    rect(x, y, r.w, r.h)
}

/// Position a solo floating Live Activity pill (`Side::Live`) on the magnetic top/bottom grid.
/// `pos.slot` spans `-4..=4` (`0` = dead center, `-4` = left margin, `+4` = right margin).
pub fn live_float_rect(ctx: Ctx, pos: LiveFloatPos, w: f32, h: f32) -> Rect {
    const PAD: f32 = 14.0;
    let w = w.min((ctx.w - 2.0 * PAD).max(1.0));
    let h = h.min((ctx.h - 2.0 * PAD).max(1.0));
    let slot = pos.slot.clamp(LiveFloatPos::SLOT_MIN, LiveFloatPos::SLOT_MAX) as f32;
    let frac = (slot + 4.0) / 8.0; // -4 -> 0.0 (left), 0 -> 0.5 (center), +4 -> 1.0 (right)
    let span = (ctx.w - 2.0 * PAD - w).max(0.0);
    let x = (PAD + span * frac).round();
    let y = match pos.edge {
        FloatEdge::Bottom => (ctx.h - MARGIN - h).round(),
        FloatEdge::Top => MARGIN.round(),
    };
    rect(x, y.clamp(MARGIN, (ctx.h - h - MARGIN).max(MARGIN)), w, h)
}

/// Snap a desktop cursor `(x, y)` in interface units to the nearest magnetic `(FloatEdge, slot in -4..=4)`.
pub fn nearest_live_pos(ctx: Ctx, x: f32, y: f32) -> LiveFloatPos {
    const PAD: f32 = 14.0;
    let edge = if y < ctx.h * 0.5 { FloatEdge::Top } else { FloatEdge::Bottom };
    let span = (ctx.w - 2.0 * PAD).max(1.0);
    let frac = ((x - PAD) / span).clamp(0.0, 1.0);
    let slot = ((frac * 8.0).round() as i8 - 4).clamp(LiveFloatPos::SLOT_MIN, LiveFloatPos::SLOT_MAX);
    LiveFloatPos { edge, slot }
}

/// Place a standalone notification or screenshot toast card at the user's chosen screen anchor.
/// If the chosen edge/corner is occupied by Smooth's own visible bar (`bar_bounds`) or an open
/// panel (`avoid`), smoothly places the toast on the opposite side so it never collides.
pub fn toast(st: &State, ctx: Ctx, s: (f32, f32), bar_here: bool, bar_bounds: Option<Rect>, avoid: Option<Rect>) -> Rect {
    const PAD: f32 = 14.0;
    let w = s.0.min((ctx.w - 2.0 * PAD).max(1.0));
    let h = s.1.min((ctx.h - 2.0 * PAD).max(1.0));
    let bar_clear = strip(st) + 10.0;
    let edge = st.cfg.bar.edge;
    let split = st.cfg.bar.has_split_edges();
    let left_x = PAD;
    let center_x = ((ctx.w - w) / 2.0).round();
    let right_x = ctx.w - PAD - w;
    let top_y = if bar_here && (edge == Edge::Top || split) { bar_clear } else { PAD };
    let bottom_y = if bar_here && (edge == Edge::Bottom || split) { ctx.h - bar_clear - h } else { ctx.h - PAD - h };

    let place = |anchor: NotifyAnchor| -> Rect {
        let (x, y) = match anchor {
            NotifyAnchor::TopLeft => (left_x, top_y),
            NotifyAnchor::TopCenter => (center_x, top_y),
            NotifyAnchor::TopRight => (right_x, top_y),
            NotifyAnchor::BottomLeft => (left_x, bottom_y),
            NotifyAnchor::BottomCenter | NotifyAnchor::InPill => (center_x, bottom_y),
            NotifyAnchor::BottomRight => (right_x, bottom_y),
        };
        rect(x.clamp(PAD, (ctx.w - w - PAD).max(PAD)).round(), y.clamp(PAD, (ctx.h - h - PAD).max(PAD)).round(), w, h)
    };
    let hits = |r: Rect, other: Rect, pad: f32| {
        r.x < other.right() + pad && r.right() > other.x - pad && r.y < other.bottom() + pad && r.bottom() > other.y - pad
    };
    let clear = |r: Rect| {
        let ok_panel = avoid.is_none_or(|p| !hits(r, p, 8.0));
        let ok_bar = bar_bounds.filter(|_| bar_here).is_none_or(|b| !hits(r, b, 6.0));
        ok_panel && ok_bar
    };

    let anchor = st.cfg.alerts.anchor;
    let candidates: [NotifyAnchor; 4] = match anchor {
        NotifyAnchor::BottomRight => [NotifyAnchor::BottomRight, NotifyAnchor::BottomLeft, NotifyAnchor::TopRight, NotifyAnchor::TopLeft],
        NotifyAnchor::BottomLeft => [NotifyAnchor::BottomLeft, NotifyAnchor::BottomRight, NotifyAnchor::TopLeft, NotifyAnchor::TopRight],
        NotifyAnchor::TopRight => [NotifyAnchor::TopRight, NotifyAnchor::TopLeft, NotifyAnchor::BottomRight, NotifyAnchor::BottomLeft],
        NotifyAnchor::TopLeft => [NotifyAnchor::TopLeft, NotifyAnchor::TopRight, NotifyAnchor::BottomLeft, NotifyAnchor::BottomRight],
        NotifyAnchor::BottomCenter | NotifyAnchor::InPill => {
            if bar_here && edge == Edge::Bottom {
                [NotifyAnchor::TopCenter, NotifyAnchor::BottomRight, NotifyAnchor::BottomLeft, NotifyAnchor::TopRight]
            } else {
                [NotifyAnchor::BottomCenter, NotifyAnchor::TopCenter, NotifyAnchor::BottomRight, NotifyAnchor::BottomLeft]
            }
        }
        NotifyAnchor::TopCenter => {
            if bar_here && edge == Edge::Top {
                [NotifyAnchor::BottomCenter, NotifyAnchor::TopRight, NotifyAnchor::TopLeft, NotifyAnchor::BottomRight]
            } else {
                [NotifyAnchor::TopCenter, NotifyAnchor::BottomCenter, NotifyAnchor::TopRight, NotifyAnchor::TopLeft]
            }
        }
    };

    for cand in candidates {
        let r = place(cand);
        if clear(r) {
            return r;
        }
    }

    // Fallback: pick whichever candidate clears the open panel (even if narrow screen puts it near the bar).
    for cand in candidates {
        let r = place(cand);
        if avoid.is_none_or(|p| !hits(r, p, 8.0)) {
            return r;
        }
    }

    let mut r = place(candidates[0]);
    if let Some(panel) = avoid {
        let above = panel.y - 12.0 - h;
        let below = panel.bottom() + 12.0;
        if above >= PAD {
            r.y = above.round();
        } else if below + h <= ctx.h - PAD {
            r.y = below.round();
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumo_compose::Gfx;
    fn screen(w: f32, h: f32) -> (Ctx, State) {
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        (Ctx { apps: 0, monitor: 0, w, h }, State::new(Default::default(), look))
    }
    fn shared() -> Shared {
        Gfx::fonts().unwrap()
    }
    #[test]
    fn tray_only_takes_space_for_visible_pins() {
        let sh = shared();
        let (mut ctx, mut st) = screen(1920.0, 1080.0);
        let original = islands(&st, &sh, &mut ctx, None);
        st.cfg.bar.toggle_tray_pin("app:chat:1");
        assert_eq!(islands(&st, &sh, &mut ctx, None), original);
        let mut icon = lumo_platform::tray::Icon::default();
        icon.pin_key = "app:chat:1".into();
        icon.image = Some(lumo_platform::image::Pixels { w: 1, h: 1, bgra: vec![255; 4] }.into());
        st.tray.push(icon);
        let shown = islands(&st, &sh, &mut ctx, None);
        assert!(shown.iter().any(|(i, r)| *i == Island::Tray && r.w > 0.0));
        st.tray[0].hidden = true;
        assert_eq!(islands(&st, &sh, &mut ctx, None), original);
        st.tray[0].hidden = false;
        assert_eq!(islands(&st, &sh, &mut ctx, None), shown);
        for i in 2..=30 {
            let mut other = st.tray[0].clone();
            other.pin_key = format!("app:chat:{i}");
            st.cfg.bar.toggle_tray_pin(&other.pin_key);
            st.tray.push(other);
        }
        let width = bar::size(&st, &sh, ctx, Island::Tray).0;
        assert!(width > 42.0 && width <= ctx.w * 0.2);
    }

    #[test]
    fn neighbours_make_room_for_an_open_panel() {
        let sh = shared();
        for (w, h) in [(1920.0, 1080.0), (2560.0, 1440.0), (1366.0, 768.0), (1080.0, 1920.0)] {
            for grown in [None, Some((Island::Pill, (456.0, 700.0))), Some((Island::Status, (384.0, 500.0)))] {
                let (mut ctx, st) = screen(w, h);
                let v = islands(&st, &sh, &mut ctx, grown);
                assert!(v.iter().any(|i| i.0 == Island::Pill));
                if let Some((i, s)) = grown {
                    let r = v.iter().find(|x| x.0 == i).unwrap().1;
                    assert_eq!((r.w, r.h), s);
                }
                for (i, r) in &v {
                    assert!(r.x >= 0.0 && r.right() <= w && r.y >= 0.0 && r.bottom() <= h, "{i:?} {r:?} on {w}x{h}");
                }
            }
        }
    }
    #[test]
    fn popovers_clear_the_bar_on_both_edges() {
        let sh = shared();
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (800.0, 600.0), (540.0, 960.0)] {
            let (mut ctx, mut st) = screen(w, h);
            for edge in [Edge::Bottom, Edge::Top] {
                st.cfg.bar.edge = edge;
                let row = islands(&st, &sh, &mut ctx, None);
                for (_, from) in &row {
                    for size in [(640.0, 740.0), (800.0, 478.0), (384.0, 500.0)] {
                        let r = popover(&st, ctx, *from, size);
                        assert!(r.x >= MARGIN && r.right() <= w - MARGIN && r.y >= MARGIN && r.bottom() <= h - MARGIN, "{r:?} on {w}x{h}");
                        for (_, island) in &row {
                            match edge {
                                Edge::Bottom => assert!(r.bottom() + 10.0 <= island.y),
                                Edge::Top => assert!(r.y >= island.bottom() + 10.0),
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn start_and_search_share_an_anchor() {
        let (ctx, mut st) = screen(1920.0, 1080.0);
        st.cfg.bar.magnify = false;
        let button = rect(902.0, 1033.0, 36.0, 32.0);
        for size in [(640.0, 615.0), (800.0, 478.0)] {
            let r = popover(&st, ctx, button, size);
            assert_eq!((r.w, r.h), size);
            assert_eq!(r.cx(), button.cx());
            assert_eq!(r.bottom(), ctx.h - MARGIN - bar::height(&st) - 10.0);
        }
    }
    #[test]
    fn split_top_bottom_islands_and_center_start_clearance() {
        let sh = shared();
        let (mut ctx, mut st) = screen(1920.0, 1080.0);
        st.cfg.bar.set_island_edge(Island::Clock, FloatEdge::Top);
        st.cfg.bar.set_island_edge(Island::Status, FloatEdge::Top);
        let placed = islands(&st, &sh, &mut ctx, None);
        let clock = placed.iter().find(|(i, _)| *i == Island::Clock).unwrap().1;
        let status = placed.iter().find(|(i, _)| *i == Island::Status).unwrap().1;
        let apps = placed.iter().find(|(i, _)| *i == Island::Apps).unwrap().1;
        let pill = placed.iter().find(|(i, _)| *i == Island::Pill).unwrap().1;
        assert!(clock.y < 30.0 && status.y < 30.0, "Top-placed islands must sit at Top edge");
        assert!(apps.bottom() > ctx.h - 30.0 && pill.bottom() > ctx.h - 30.0, "Bottom islands must sit at Bottom edge");
        // Popovers anchored to Top islands open DOWNWARD; Bottom islands open UPWARD.
        let top_pop = above(&st, ctx, status, (360.0, 300.0), 10.0);
        let bot_pop = above(&st, ctx, apps, (360.0, 300.0), 10.0);
        assert!(top_pop.y >= status.bottom() + 9.0);
        assert!(bot_pop.bottom() <= apps.y - 9.0);
        // Center Start sits horizontally centered directly above the bottom bar (12 DIP gap, never middle of screen!).
        let start = center_start(&st, ctx, (640.0, 560.0));
        assert!((start.cx() - ctx.w * 0.5).abs() <= 1.0);
        assert!((apps.y - start.bottom() - 12.0).abs() <= 1.0);
        st.cfg.bar.edge = Edge::Top;
        let start_top = center_start(&st, ctx, (640.0, 560.0));
        assert!((start_top.cx() - ctx.w * 0.5).abs() <= 1.0);
        assert!((start_top.y - (MARGIN + bar::height(&st) + 12.0)).abs() <= 1.0);
    }
    #[test]
    fn the_button_for_the_desktop_goes_to_the_corner() {
        let sh = shared();
        let (mut ctx, mut st) = screen(1536.4, 864.0);
        let bh = bar::height(&st);
        let g = gap(&st);
        let before = islands(&st, &sh, &mut ctx, None);
        st.cfg.bar.order.push(Island::ShowDesktop);
        let mut after = islands(&st, &sh, &mut ctx, None);
        let (i, r) = after.pop().unwrap();
        assert_eq!((i, r.w, r.h), (Island::ShowDesktop, bh, bh));
        assert!((ctx.w - MARGIN - 1.0..=ctx.w - MARGIN).contains(&r.right()));
        assert_eq!(after, before, "the others do not make room for it");
        // It gives way to a panel that needs its place.
        for (w, stays) in [(300.0, true), (1500.0, false)] {
            let v = islands(&st, &sh, &mut ctx, Some((Island::Pill, (w, 500.0))));
            assert_eq!(v.iter().any(|(i, _)| *i == Island::ShowDesktop), stays);
        }
        // Anywhere else, and without room to stand apart, it is one of the row.
        st.cfg.bar.order.rotate_right(1);
        let v = islands(&st, &sh, &mut ctx, None);
        assert_eq!((v[0].0, v[0].1.right() + g), (Island::ShowDesktop, v[1].1.x));
        st.cfg.bar.order.rotate_left(1);
        let w = before.last().unwrap().1.right() - before[0].1.x + 2.0 * MARGIN + g + bh;
        let v = islands(&st, &sh, &mut screen(w, 864.0).0, None);
        assert_eq!(v[v.len() - 2].1.right() + g, v[v.len() - 1].1.x);
    }
    #[test]
    fn a_full_bar_gives_up_widgets_before_apps() {
        let sh = shared();
        let mut st = screen(0.0, 0.0).1;
        // One that may stand apart from the row has a test of its own.
        st.cfg.bar.order = Island::ALL.iter().copied().filter(|i| *i != Island::ShowDesktop).collect();
        for w in [1920.0, 1366.0, 1080.0, 800.0] {
            let mut ctx = screen(w, 900.0).0;
            let v = islands(&st, &sh, &mut ctx, None);
            for must in [Island::Pill, Island::Status, Island::Apps] {
                assert!(v.iter().any(|i| i.0 == must), "{must:?} on {w}");
            }
            let (first, last) = (v[0].1, v[v.len() - 1].1);
            assert!(first.x >= MARGIN && (first.x - (w - last.right())).abs() <= 1.0, "{first:?} {last:?} on {w}");
        }
    }
    #[test]
    fn panels_and_menus_stay_on_the_screen() {
        let (ctx, st) = screen(1366.0, 768.0);
        for x in [0.0, 700.0, 1366.0] {
            let r = above(&st, ctx, rect(x, 720.0, 40.0, 40.0), (400.0, 600.0), 10.0);
            assert!(r.x >= MARGIN && r.right() <= ctx.w - MARGIN && r.y >= MARGIN && r.bottom() < 720.0);
            let r = at(&st, ctx, x, 767.0, (200.0, 300.0));
            assert!(r.x >= MARGIN && r.right() <= ctx.w - MARGIN && r.bottom() <= ctx.h);
        }
    }
    #[test]
    fn toast_placement_respects_all_anchors_bar_clearance_and_open_panels() {
        let (ctx, mut st) = screen(1920.0, 1080.0);
        let sz = (360.0, 76.0);
        let bar_box = Some(rect(560.0, 1028.0, 800.0, 44.0));
        for anchor in [
            NotifyAnchor::TopLeft,
            NotifyAnchor::TopCenter,
            NotifyAnchor::TopRight,
            NotifyAnchor::BottomLeft,
            NotifyAnchor::BottomCenter,
            NotifyAnchor::BottomRight,
        ] {
            st.cfg.alerts.anchor = anchor;
            let r = toast(&st, ctx, sz, true, bar_box, None);
            assert!(r.x >= 14.0 && r.right() <= ctx.w - 14.0 && r.y >= 14.0 && r.bottom() <= ctx.h - 14.0, "{anchor:?}: {r:?}");
            if matches!(anchor, NotifyAnchor::BottomLeft | NotifyAnchor::BottomCenter | NotifyAnchor::BottomRight) {
                assert!(r.bottom() <= ctx.h - strip(&st), "{anchor:?} must clear bottom bar");
            }
        }
        // BottomCenter when bottom bar is visible flips cleanly to opposite TopCenter so it never sits on the bar.
        st.cfg.alerts.anchor = NotifyAnchor::BottomCenter;
        let opp_bar = toast(&st, ctx, sz, true, bar_box, None);
        assert!(opp_bar.y <= 24.0, "BottomCenter should flip to TopCenter when bottom bar is visible: {opp_bar:?}");
        // Jumps cleanly to the opposite left corner when an open right panel occupies BottomRight
        // so bouncy slide-in / slide-out exits off the left edge instead of slicing through Quick Settings!
        st.cfg.alerts.anchor = NotifyAnchor::BottomRight;
        let quick = rect(1520.0, 480.0, 384.0, 540.0);
        let r = toast(&st, ctx, sz, true, bar_box, Some(quick));
        assert!(r.x <= 20.0 && r.right() <= quick.x - 10.0, "toast should jump to opposite corner: {r:?}");
        // When both bottom corners are blocked, flips cleanly to TopRight.
        let wide_bottom = rect(10.0, 760.0, 1900.0, 280.0);
        let top_right = toast(&st, ctx, sz, true, bar_box, Some(wide_bottom));
        assert!(top_right.y <= 24.0 && top_right.right() >= ctx.w - 24.0, "toast should flip to TopRight: {top_right:?}");
        // When bar is hidden, bottom toast drops cleanly close to bottom edge.
        let hidden = toast(&st, ctx, sz, false, None, None);
        let visible = toast(&st, ctx, sz, true, bar_box, None);
        assert!(hidden.bottom() > visible.bottom());
    }

    #[test]
    fn live_float_rect_centers_by_default_and_snaps_top_bottom_grid() {
        let (ctx, _) = screen(1920.0, 1080.0);
        let center = live_float_rect(ctx, LiveFloatPos::default(), 180.0, 44.0);
        assert!((center.cx() - 960.0).abs() <= 1.0, "default slot 0 must be dead center: {center:?}");
        assert_eq!(center.bottom(), 1080.0 - MARGIN);

        let top_left = live_float_rect(ctx, LiveFloatPos { edge: FloatEdge::Top, slot: -4 }, 180.0, 44.0);
        assert_eq!(top_left.x, 14.0);
        assert_eq!(top_left.y, MARGIN);

        let top_right = live_float_rect(ctx, LiveFloatPos { edge: FloatEdge::Top, slot: 4 }, 180.0, 44.0);
        assert_eq!(top_right.right(), 1920.0 - 14.0);
        assert_eq!(top_right.y, MARGIN);

        assert_eq!(nearest_live_pos(ctx, 960.0, 1000.0), LiveFloatPos { edge: FloatEdge::Bottom, slot: 0 });
        assert_eq!(nearest_live_pos(ctx, 20.0, 80.0), LiveFloatPos { edge: FloatEdge::Top, slot: -4 });
        assert_eq!(nearest_live_pos(ctx, 1900.0, 80.0), LiveFloatPos { edge: FloatEdge::Top, slot: 4 });
    }

    #[test]
    fn above_flips_and_stays_inside_viewport() {
        let (ctx, mut st) = screen(1920.0, 1080.0);
        // Bottom bar: tooltip near the top of the screen flips cleanly below `from` instead of clipping `y < 6`.
        st.cfg.bar.edge = Edge::Bottom;
        let near_top = rect(400.0, 10.0, 34.0, 34.0);
        let tip = above(&st, ctx, near_top, (80.0, 28.0), 6.0);
        assert!(tip.y >= 6.0, "tooltip must never clip top edge: {tip:?}");
        assert!(tip.y >= near_top.bottom() + 5.0, "tooltip near top should flip below anchor: {tip:?}");

        // Top bar: tooltip near the bottom of the screen flips cleanly above `from`.
        st.cfg.bar.edge = Edge::Top;
        let near_bot = rect(400.0, 1040.0, 34.0, 34.0);
        let tip_bot = above(&st, ctx, near_bot, (80.0, 28.0), 6.0);
        assert!(tip_bot.bottom() <= ctx.h - 6.0, "tooltip must never clip bottom edge: {tip_bot:?}");
        assert!(tip_bot.bottom() <= near_bot.y - 5.0, "tooltip near bottom should flip above anchor: {tip_bot:?}");
    }
}
