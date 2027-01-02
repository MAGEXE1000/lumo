//! "In background" panel morphed from the `^` chevron on the Status pill:
//! calm tray app grid with native right-click menu (`Menu::TrayApp`), drag-to-hide zone
//! (`st.tray_hidden_rect`), collapsible `Hidden` row with `Show all`, and "What uses memory".
use super::ai::fit_line;
use crate::state::*;
use crate::ui::*;
use lumo_core::config::Island;
use lumo_core::i18n::tr;
use lumo_core::rect;

const W: f32 = 368.0;
const PAD: f32 = 16.0;
const COLS: usize = 3;
const TILE_H: f32 = 96.0;
const MAX_VISIBLE_ROWS: usize = 3;

fn visible_tray(st: &State) -> Vec<usize> {
    st.tray
        .iter()
        .enumerate()
        .filter(|(idx, i)| i.available() && !st.cfg.bar.is_tray_hidden(&st.tray_key_for(*idx)))
        .map(|(i, _)| i)
        .collect()
}

fn hidden_tray(st: &State) -> Vec<usize> {
    st.tray
        .iter()
        .enumerate()
        .filter(|(idx, i)| i.available() && st.cfg.bar.is_tray_hidden(&st.tray_key_for(*idx)))
        .map(|(i, _)| i)
        .collect()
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
    let hidden_n = hidden_tray(st).len();
    let rows = n.div_ceil(COLS).clamp(1, MAX_VISIBLE_ROWS) as f32;
    let grid_h = if n == 0 { 82.0 } else { rows * TILE_H };
    let hidden_h = if hidden_n > 0 { 52.0 } else { 42.0 };
    let h = PAD + 34.0 + 12.0 + grid_h + 10.0 + hidden_h + 10.0 + 62.0 + PAD;
    (W, h.min(ctx.h - 28.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);

    ui.out.entrance = Some(Entrance::card(0));
    // Header: "In background" + crisp stadium "Pin icons" pill button.
    let mut head = a.cut_top(34.0);
    let pin_lbl = tr("Pin icons");
    let pw = ui.p.measure(pin_lbl, 12.8, 700).ceil() + 46.0;
    let pin_r = head.cut_right(pw).center(pw, 30.0);
    ui.p.fill(pin_r, 15.0, c.card);
    let mut pr = pin_r.center((ui.p.measure(pin_lbl, 12.8, 700) + 22.0).min(pin_r.w - 14.0), pin_r.h);
    ui.p.icon(g::PIN, pr.cut_left(16.0), 15.0, c.text);
    pr.cut_left(6.0);
    ui.text(pin_lbl, pr, 12.8, 700, c.text);
    ui.spot(pin_r, pin_lbl, 15.0, Act::Open(What::Quick(Quick::Tray)));
    ui.back_button(&mut head, Act::PanelBack);
    ui.enter_heading("bg:hdr:title", tr("In background"), head, 17.5, 700, c.text, lumo_compose::Align::Left);
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);

    // Bottom "What uses memory" navigation card.
    let mem_card = a.cut_bottom(62.0);
    ui.section_break(a.bottom() - 5.0);
    a.cut_bottom(10.0);
    ui.card(mem_card);
    ui.spot(mem_card, tr("What uses memory"), c.card_radius, Act::Open(What::Widget(Island::Memory)));
    let mut mc = mem_card.inset(14.0, 0.0);
    let ring = mc.cut_left(34.0);
    let mem_v = if st.stats.mem_total > 0 { st.stats.mem_used as f32 / st.stats.mem_total as f32 } else { 0.55 };
    ui.p.ring(ring.cx(), ring.cy(), 14.0, 3.2, mem_v, c.text, c.track);
    ui.p.icon(g::CPU, ring, 13.5, c.text);
    mc.cut_left(12.0);
    ui.p.icon(g::RIGHT, mc.cut_right(18.0), 15.5, c.dim);
    ui.text(tr("What uses memory"), rect(mc.x, mc.y + 10.0, mc.w, 20.0), 14.2, 700, c.text);
    ui.text(tr("And what starts with Windows"), rect(mc.x, mc.y + 31.0, mc.w, 17.0), 12.0, 500, c.dim);

    // Drag-to-hide zone & Hidden apps strip (`st.tray_hidden_rect` recorded for live drag-drop!).
    let hidden = hidden_tray(st);
    let drop_over = st.tray_drag_over_hidden;
    let zone_h = if !hidden.is_empty() { 52.0 } else { 42.0 };
    let zone = a.cut_bottom(zone_h);
    ui.section_break(a.bottom() - 5.0);
    a.cut_bottom(10.0);
    *st.tray_hidden_rect.borrow_mut() = Some(zone);

    let zone_bg = if drop_over {
        c.accent.alpha(if c.dark { 0.18 } else { 0.12 })
    } else {
        c.well
    };
    ui.p.fill(zone, 12.0, zone_bg);
    ui.p.stroke(zone, 12.0, if drop_over { 1.4 } else { 1.0 }, if drop_over { c.accent } else { c.line });

    if !hidden.is_empty() && st.tray_drag_key.is_none() {
        let mut zr = zone.inset(11.0, 0.0);
        let sa_lbl = tr("Show all");
        let saw = ui.p.measure(sa_lbl, 11.4, 700).ceil() + 20.0;
        let sa_r = zr.cut_right(saw).center(saw, 24.0);
        ui.p.fill(sa_r, 12.0, c.card);
        ui.center(sa_lbl, sa_r, 11.4, 700, c.accent);
        ui.spot(sa_r, sa_lbl, 12.0, Act::TrayShowAllHidden);
        zr.cut_right(8.0);

        ui.p.icon(g::HIDE, zr.cut_left(16.0), 14.0, c.dim);
        zr.cut_left(7.0);
        let h_lbl = format!("{} ({})", tr("Hidden"), hidden.len());
        let hw = ui.p.measure(&h_lbl, 11.8, 700).ceil() + 8.0;
        ui.text(&h_lbl, zr.cut_left(hw.min(zr.w)), 11.8, 700, c.dim);
        // Show mini icons of hidden apps (click any hidden icon to reveal it back!).
        for &hi in hidden.iter().take(4) {
            if zr.w < 24.0 {
                break;
            }
            let ic = zr.cut_left(24.0).center(20.0, 20.0);
            ui.picture(&IconRef::File(format!("tray:{hi}")), ic);
            let hkey = st.tray_key_for(hi);
            let s = ui.spot(ic, &short_tray_name(st, hi), 6.0, Act::TrayToggleHide(hkey));
            s.alt = Act::Open(What::Menu(Menu::TrayApp(hi)));
            s.tip = Some(short_tray_name(st, hi));
        }
    } else {
        let mut zr = zone.inset(12.0, 0.0);
        ui.p.icon(g::HIDE, zr.cut_left(18.0), 14.5, if drop_over { c.accent } else { c.faint });
        zr.cut_left(7.0);
        ui.text(
            &fit_line(ui, tr("Drag an app here to hide it"), zr.w, 11.8, if drop_over { 700 } else { 500 }),
            zr,
            11.8,
            if drop_over { 700 } else { 500 },
            if drop_over { c.accent } else { c.dim },
        );
    }

    // 3-column scrollable tray icon grid.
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
            let hide_key = st.tray_key_for(i);
            let dragging_self = st.tray_drag_key.as_deref() == Some(hide_key.as_str());
            let tile = rect(cell.cx() - 30.0, cell.y + 2.0, 60.0, 60.0);
            ui.p.fill(tile, 15.0, if dragging_self { c.well } else { c.card });
            if dragging_self {
                ui.p.stroke(tile, 15.0, 1.2, c.accent);
            }
            ui.picture(&IconRef::File(format!("tray:{i}")), tile.center(36.0, 36.0));
            ui.center(
                &fit_line(ui, &name, cell.w - 4.0, 11.4, 600),
                rect(cell.x + 2.0, tile.bottom() + 6.0, cell.w - 4.0, 18.0),
                11.4,
                600,
                if dragging_self { c.faint } else { c.dim },
            );
            let s = ui.spot(cell.inset(1.0, 1.0), &name, 15.0, Act::Tray(i));
            s.alt = Act::Open(What::Menu(Menu::TrayApp(i)));
            s.drag = Some(hide_key);
            s.tip = Some(tray_tip(st, i));
        }
    }
}
