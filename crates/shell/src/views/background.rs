//! "In background" panel morphed from the `^` chevron on the Status pill:
//! 4-column tray app tile grid, quick open / context-menu / quit, and "What uses memory" shortcut.
use crate::state::*;
use crate::ui::*;
use smooth_core::config::Island;
use smooth_core::i18n::tr;
use smooth_core::rect;

const W: f32 = 368.0;
const PAD: f32 = 16.0;
const COLS: usize = 3;
const TILE_H: f32 = 102.0;
const MAX_VISIBLE_ROWS: usize = 3;

fn visible_tray(st: &State) -> Vec<usize> {
    st.tray.iter().enumerate().filter(|(_, i)| i.available()).map(|(i, _)| i).collect()
}

fn short_tray_name(st: &State, i: usize) -> String {
    if let Some(bg) = st.background.iter().find(|b| b.tray_index == i) {
        if !bg.name.trim().is_empty() {
            return bg.name.clone();
        }
    }
    let tip = st.tray[i].tip.trim();
    if tip.is_empty() {
        return tr("App in the background").to_string();
    }
    tip.lines().next().unwrap_or(tip).split(" - ").next().unwrap_or(tip).trim().to_string()
}

fn tray_tip(st: &State, i: usize) -> String {
    let name = short_tray_name(st, i);
    if let Some(bg) = st.background.iter().find(|b| b.tray_index == i).filter(|b| b.memory > 0) {
        format!("{name} · {}", bytes(bg.memory))
    } else {
        name
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let n = visible_tray(st).len();
    let rows = n.div_ceil(COLS).clamp(1, MAX_VISIBLE_ROWS) as f32;
    let grid_h = if n == 0 { 88.0 } else { rows * TILE_H };
    let h = PAD + 34.0 + 12.0 + grid_h + 10.0 + 38.0 + 12.0 + 64.0 + PAD;
    (W, h.min(ctx.h - 28.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);

    ui.out.entrance = Some(Entrance::card(0));
    // Header: "In background" + crisp stadium "Pin icons" pill button.
    let mut head = a.cut_top(34.0);
    let pin_lbl = tr("Pin icons");
    let pw = ui.p.measure(pin_lbl, 13.0, 700).ceil() + 48.0;
    let pin_r = head.cut_right(pw).center(pw, 32.0);
    ui.p.fill(pin_r, 16.0, c.card);
    let mut pr = pin_r.center((ui.p.measure(pin_lbl, 13.0, 700) + 23.0).min(pin_r.w - 14.0), pin_r.h);
    ui.p.icon(g::PIN, pr.cut_left(17.0), 16.0, c.text);
    pr.cut_left(6.0);
    ui.text(pin_lbl, pr, 13.0, 700, c.text);
    ui.spot(pin_r, pin_lbl, 16.0, Act::Open(What::Quick(Quick::Tray)));
    ui.enter_heading("bg:hdr:title", tr("In background"), head, 17.5, 700, c.text, smooth_compose::Align::Left);
    a.cut_top(12.0);

    // Bottom "What uses memory" navigation card (morphs cleanly to Memory panel).
    let mem_card = a.cut_bottom(64.0);
    a.cut_bottom(12.0);
    ui.card(mem_card);
    ui.spot(mem_card, tr("What uses memory"), c.card_radius, Act::Open(What::Widget(Island::Memory)));
    let mut mc = mem_card.inset(14.0, 0.0);
    let ring = mc.cut_left(34.0);
    let mem_v = if st.stats.mem_total > 0 { st.stats.mem_used as f32 / st.stats.mem_total as f32 } else { 0.55 };
    ui.p.ring(ring.cx(), ring.cy(), 14.0, 3.2, mem_v, c.text, c.track);
    ui.p.icon(g::CPU, ring, 13.5, c.text);
    mc.cut_left(12.0);
    ui.p.icon(g::RIGHT, mc.cut_right(18.0), 15.5, c.dim);
    ui.text(tr("What uses memory"), rect(mc.x, mc.y + 11.0, mc.w, 21.0), 14.5, 700, c.text);
    ui.text(tr("And what starts with Windows"), rect(mc.x, mc.y + 33.0, mc.w, 18.0), 12.5, 500, c.dim);

    // Helper caption below the icon grid.
    let cap = a.cut_bottom(38.0);
    a.cut_bottom(10.0);
    ui.para(tr("A click opens the app. A right click gives its own menu, with a way to quit."), cap.inset(2.0, 0.0), 12.2, c.dim);

    // 4-column scrollable tray icon grid.
    let items = visible_tray(st);
    if items.is_empty() {
        ui.empty(a, g::APPS, tr("No tray icons"), tr("Running background apps appear here"));
    } else {
        let total = items.len().div_ceil(COLS) as f32 * TILE_H;
        ui.out.body = Some((a, total));
    }
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let items = visible_tray(st);
    for row_items in items.chunks(COLS) {
        for (&i, cell) in row_items.iter().zip(a.cut_top(TILE_H).columns(COLS, 8.0)) {
            let name = short_tray_name(st, i);
            let tile = rect(cell.cx() - 32.0, cell.y + 2.0, 64.0, 64.0);
            ui.p.fill(tile, 16.0, c.card);
            ui.picture(&IconRef::File(format!("tray:{i}")), tile.center(38.0, 38.0));
            ui.p.text(
                &name,
                rect(cell.x, tile.bottom() + 5.0, cell.w, 30.0),
                smooth_compose::TextStyle { size: 11.8, weight: 600, align: smooth_compose::Align::Center, color: c.dim, wrap: true },
            );
            let s = ui.spot(cell.inset(1.0, 1.0), &name, 16.0, Act::Tray(i));
            s.alt = Act::TrayMenu(i);
            s.tip = Some(tray_tip(st, i));
        }
    }
}
