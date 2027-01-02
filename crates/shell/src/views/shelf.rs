//! Drag-and-drop File Shelf (`What::Shelf`): carry files, folders & links across Spaces and apps,
//! convert/compress/strip-EXIF on images, zip all files in one click, and drag single items or
//! everything straight out into Explorer, Discord, browsers, or VS Code.
use crate::state::*;
use crate::ui::*;
use lumo_compose::{Align, TextStyle};
use lumo_core::color::Color;
use lumo_core::i18n::{plural, tr};
use lumo_core::{rect, Rect};
use lumo_platform::shelf_ops::{is_supported_image, ImageFormat};

const W: f32 = 432.0;
const PAD: f32 = 16.0;
const HEAD_H: f32 = 36.0;
const DROP_BANNER_H: f32 = 42.0;
const DROP_CARD_H: f32 = 152.0;
const DROP_INCOMING_H: f32 = 64.0;
const DROP_ERR_H: f32 = 76.0;
const DROP_PAIRED_ROW_H: f32 = 34.0;
const STATUS_BANNER_H: f32 = 34.0;
const ROW_H: f32 = 58.0;
const IMG_ROW_H: f32 = 88.0;
const ROW_GAP: f32 = 6.0;
const FOOT_H: f32 = 42.0;
const EMPTY_BODY_H: f32 = 176.0;

fn is_image_item(item: &ShelfItem) -> bool {
    !item.is_dir && item.path.as_deref().is_some_and(is_supported_image)
}

fn item_row_h(item: &ShelfItem) -> f32 {
    if is_image_item(item) { IMG_ROW_H } else { ROW_H }
}

fn items_total_height(st: &State) -> f32 {
    if st.shelf.is_empty() {
        return 0.0;
    }
    let sum: f32 = st.shelf.iter().map(item_row_h).sum();
    sum + ROW_GAP * st.shelf.len().saturating_sub(1) as f32 + 4.0
}

fn drop_card_height(st: &State) -> f32 {
    if st.drop.active || st.drop.error.is_some() {
        let base = if st.drop.active { DROP_CARD_H } else { DROP_ERR_H };
        let has_footer = !st.cfg.drop.paired.is_empty() || st.drop.active;
        if !has_footer {
            return base;
        }
        let extra_rows = st.cfg.drop.paired.len().saturating_sub(1).div_ceil(2) as f32;
        base + 8.0 + DROP_PAIRED_ROW_H + extra_rows * 28.0
    } else if st.drop.incoming.is_some() {
        DROP_INCOMING_H
    } else {
        0.0
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let banner = if st.drag_over_shelf { DROP_BANNER_H + 10.0 } else { 0.0 };
    let dch = drop_card_height(st);
    let drop_card = if dch > 0.0 { dch + 10.0 } else { 0.0 };
    let status_h = if st.shelf_busy.is_some() || st.active_shelf_result().is_some() {
        STATUS_BANNER_H + 10.0
    } else {
        0.0
    };
    let h = if st.shelf.is_empty() {
        PAD + HEAD_H + 12.0 + drop_card + banner + status_h + EMPTY_BODY_H + PAD
    } else {
        let rows_h = items_total_height(st).clamp(ROW_H, 340.0);
        PAD + HEAD_H + 12.0 + drop_card + banner + status_h + rows_h + 12.0 + FOOT_H + PAD
    };
    (W.min(ctx.w - 24.0), h.min(ctx.h - 28.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    // Header: optional `<` Back + Shelf icon badge + bold title + count pill + right-aligned Clear button.
    let mut head = a.cut_top(HEAD_H);
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);

    ui.back_button(&mut head, Act::PanelBack);

    let icon_badge = head.cut_left(32.0).center(32.0, 32.0);
    ui.p.fill(icon_badge, 10.0, c.accent.alpha(if c.dark { 0.20 } else { 0.14 }));
    ui.p.icon(g::SHELF, icon_badge, 17.0, c.accent);
    head.cut_left(10.0);

    if !st.shelf.is_empty() {
        let clr_lbl = tr("Clear all");
        let clr_w = (ui.p.measure(clr_lbl, 11.8, 700).ceil() + 20.0).clamp(58.0, 108.0);
        let clr_r = head.cut_right(clr_w).center(clr_w, 28.0);
        ui.p.fill(clr_r, 14.0, c.card);
        ui.center(clr_lbl, clr_r, 11.8, 600, c.dim);
        ui.spot(clr_r, clr_lbl, 14.0, Act::ShelfClear).tip = Some(clr_lbl.into());
        head.cut_right(6.0);
    }

    // Crisp Drop toggle pill (`g::MOBILE`) in the File Shelf header.
    // Shows a subtle green live dot when paired & ready in the background.
    let drop_on = st.drop.active;
    let drop_ready = st.cfg.drop.always_ready && !st.cfg.drop.paired.is_empty();
    let drop_lbl = "Drop";
    let drop_tw = ui.p.measure(drop_lbl, 11.6, 700).ceil();
    let dot_extra = if drop_ready && !drop_on { 11.0 } else { 0.0 };
    let drop_w = (drop_tw + 44.0 + dot_extra).clamp(74.0, 140.0);
    let drop_r = head.cut_right(drop_w).center(drop_w, 28.0);
    ui.p.fill(drop_r, 14.0, if drop_on { c.accent } else { c.card });
    if !drop_on {
        ui.p.stroke(drop_r, 14.0, 1.0, if drop_ready { c.good.alpha(0.45) } else { c.line });
    }
    let di_fg = if drop_on { c.on_accent } else { c.text };
    let mut di = drop_r.inset(10.0, 0.0);
    if drop_ready && !drop_on {
        let dr = di.cut_left(8.0);
        ui.p.circle(dr.cx() - 1.0, dr.cy(), 3.2, c.good);
        di.cut_left(3.0);
    }
    ui.p.icon(g::MOBILE, di.cut_left(15.0), 14.0, di_fg);
    di.cut_left(5.0);
    ui.text(&fit_single_line(ui, drop_lbl, di.w + 2.0, 11.6, 700), di, 11.6, 700, di_fg);
    let d_spot = ui.spot(drop_r, drop_lbl, 14.0, Act::DropToggle);
    d_spot.role = Role::Toggle(drop_on);
    d_spot.tip = Some(tr("Send files over Wi-Fi from your phone").into());
    head.cut_right(8.0);

    let title_s = tr("File Shelf");
    let title_w = (ui.p.measure(title_s, 16.5, 700).ceil() + 4.0).min(head.w);
    ui.enter_heading("shelf:hdr:title", title_s, head.cut_left(title_w), 16.5, 700, c.text, Align::Left);

    if !st.shelf.is_empty() && head.w >= 34.0 {
        head.cut_left(8.0);
        let cnt = st.shelf.len().to_string();
        let bw = (ui.p.measure(&cnt, 11.0, 700).ceil() + 14.0).max(24.0).min(head.w);
        let pill = head.cut_left(bw).center(bw, 20.0);
        ui.p.fill(pill, 10.0, c.accent.alpha(if c.dark { 0.22 } else { 0.14 }));
        ui.center(&cnt, pill, 11.0, 700, c.accent);
    }

    let dch = drop_card_height(st);
    if dch > 0.0 {
        let dc = a.cut_top(dch);
        ui.section_break(a.y + 5.0);
        a.cut_top(10.0);
        if st.drop.active || st.drop.error.is_some() {
            draw_drop_card(ui, dc);
        } else {
            draw_incoming_card(ui, dc);
        }
    }

    // Live busy progress banner (WavyBar) OR emerald confirmation pill for 3.5s.
    if let Some(busy) = &st.shelf_busy {
        let bar = a.cut_top(STATUS_BANNER_H);
        ui.section_break(a.y + 5.0);
        a.cut_top(10.0);
        ui.card(bar);
        let mut bi = bar.inset(12.0, 5.0);
        ui.text(&fit_single_line(ui, busy, bi.w, 11.4, 700), bi.cut_top(13.0), 11.4, 700, c.text);
        bi.cut_top(2.0);
        ui.wavy_progress("shelf:busy:wave", bi, -1.0, c.accent, c.track, true);
    } else if let Some(msg) = st.active_shelf_result() {
        let bar = a.cut_top(STATUS_BANNER_H);
        ui.section_break(a.y + 5.0);
        a.cut_top(10.0);
        ui.p.fill(bar, 12.0, c.good.alpha(if c.dark { 0.18 } else { 0.12 }));
        ui.p.stroke(bar, 12.0, 1.0, c.good.alpha(0.35));
        let mut bi = bar.inset(12.0, 0.0);
        ui.p.icon(g::CHECK, bi.cut_left(16.0), 13.5, c.good);
        bi.cut_left(6.0);
        ui.text(&fit_single_line(ui, msg, bi.w, 12.0, 700), bi, 12.0, 700, c.good);
    }

    // Live drop-ready highlight banner when dragging external files over Lumo.
    if st.drag_over_shelf {
        let banner = a.cut_top(DROP_BANNER_H);
        a.cut_top(10.0);
        let rad = c.card_radius.clamp(12.0, 16.0);
        ui.p.fill(banner, rad, c.accent.alpha(if c.dark { 0.18 } else { 0.12 }));
        ui.p.stroke(banner, rad, 1.5, c.accent.alpha(0.85));
        let lbl = tr("Drop files here");
        let tw = ui.p.measure(lbl, 13.0, 700).ceil();
        let group_w = (20.0 + 8.0 + tw).min(banner.w - 16.0);
        let mut inner = banner.center(group_w, 24.0);
        ui.p.icon(g::SHELF, inner.cut_left(20.0), 17.5, c.accent);
        inner.cut_left(8.0);
        ui.text(lbl, inner, 13.0, 700, c.accent);
    }

    if st.shelf.is_empty() {
        draw_empty_drop_zone(ui, a);
        return;
    }

    // Footer CTA bar: primary `Drag all (N)` + compact `Zip all` pill when >= 1 local files exist.
    let mut foot = a.cut_bottom(FOOT_H);
    ui.section_break(a.bottom() - 6.0);
    a.cut_bottom(12.0);
    let has_local_files = st.shelf.iter().any(|i| i.path.is_some());
    if has_local_files {
        let zip_lbl = tr("Zip all");
        let zip_tw = ui.p.measure(zip_lbl, 12.5, 700).ceil();
        let zip_w = (16.0 + 6.0 + zip_tw + 26.0).clamp(92.0, (foot.w * 0.48).max(168.0));
        let zip_r = foot.cut_right(zip_w);
        foot.cut_right(8.0);
        let zrad = (zip_r.h * 0.5).min(c.control_radius.max(13.0));
        ui.p.fill(zip_r, zrad, c.card);
        ui.p.stroke(zip_r, zrad, 1.0, c.line);
        let inner_w = (16.0 + 6.0 + zip_tw).min(zip_r.w - 16.0);
        let mut zi = zip_r.center(inner_w, 20.0);
        ui.p.icon(g::ARCHIVE_ZIP, zi.cut_left(16.0), 15.0, c.text);
        zi.cut_left(6.0);
        ui.text(zip_lbl, zi, 12.5, 700, c.text);
        ui.spot(zip_r, zip_lbl, zrad, Act::ShelfZipAll).tip = Some(zip_lbl.into());
    }
    draw_drag_all_cta(ui, foot, st.shelf.len());

    // Scrollable body for all held shelf items.
    ui.out.body = Some((a, items_total_height(st).max(a.h)));
}

fn draw_drop_card(ui: &mut Ui, card: Rect) {
    let (st, c) = (ui.st, ui.c);
    let rad = c.card_radius.clamp(14.0, 18.0);
    ui.p.fill(card, rad, c.card);
    ui.p.stroke(
        card,
        rad,
        1.0,
        if st.drop.incoming.is_some() { c.accent.alpha(0.75) } else { c.accent.alpha(0.32) },
    );

    if let Some(ref err) = st.drop.error {
        let mut r = card.inset(16.0, 14.0);
        if !st.cfg.drop.paired.is_empty() {
            let mut fr = r.cut_bottom(DROP_PAIRED_ROW_H);
            r.cut_bottom(8.0);
            draw_drop_footer(ui, &mut fr);
        }
        ui.text(tr("Phone Drop unavailable"), r.cut_top(24.0), 14.5, 700, c.text);
        ui.p.text(err, r, TextStyle { size: 12.2, weight: 500, align: Align::Left, color: c.bad, wrap: true });
        return;
    }

    let mut full = card.inset(12.0, 12.0);
    let footer_h = if !st.cfg.drop.paired.is_empty() || st.drop.active {
        let extra_rows = st.cfg.drop.paired.len().saturating_sub(1).div_ceil(2) as f32;
        DROP_PAIRED_ROW_H + extra_rows * 28.0
    } else {
        0.0
    };
    let footer_rect = if footer_h > 0.0 {
        let fr = full.cut_bottom(footer_h);
        full.cut_bottom(8.0);
        Some(fr)
    } else {
        None
    };

    let mut inner = full;
    let qr_side = inner.h.min(122.0);
    let qr_box = inner.cut_left(qr_side).center(qr_side, qr_side);
    ui.p.fill(qr_box, 12.0, Color::WHITE);
    if let Some(ref qr) = st.drop.qr {
        let pad = 7.0;
        let grid_s = qr_box.w - pad * 2.0;
        let mod_s = grid_s / qr.size as f32;
        let dark = lumo_core::color::rgb(0x0B0C10);
        for y in 0..qr.size {
            for x in 0..qr.size {
                if qr.get(x, y) {
                    let rx = qr_box.x + pad + x as f32 * mod_s;
                    let ry = qr_box.y + pad + y as f32 * mod_s;
                    ui.p.fill(rect(rx, ry, mod_s + 0.35, mod_s + 0.35), 0.0, dark);
                }
            }
        }
    }
    inner.cut_left(14.0);

    // Right column: title + 3-step setup guide (or live wavy transfer) + LAN address pill + Open folder button.
    let mut top = inner.cut_top(22.0);
    let live_dot = top.cut_left(14.0);
    ui.p.circle(live_dot.cx() - 2.0, live_dot.cy(), 4.2, c.good);
    ui.text(&fit_single_line(ui, tr("Install & pair phone"), top.w, 14.0, 700), top, 14.0, 700, c.text);

    if let Some((ref name, done, total)) = st.drop.incoming {
        inner.cut_top(8.0);
        let frac = if total > 0 { (done as f32 / total as f32).clamp(0.0, 1.0) } else { -1.0 };
        let pct = match (total > 0, st.drop.batch) {
            (true, Some((idx, cnt))) => format!("{idx}/{cnt} · {}%", (frac * 100.0).round() as u32),
            (true, None) => format!("{}%", (frac * 100.0).round() as u32),
            (false, Some((idx, cnt))) => format!("{idx}/{cnt} · …"),
            (false, None) => "…".into(),
        };
        let mut lr = inner.cut_top(18.0);
        let pw = ui.p.measure(&pct, 11.4, 700).ceil() + 6.0;
        ui.right(&pct, lr.cut_right(pw), 11.4, 700, c.accent);
        ui.text(&fit_single_line(ui, name, lr.w, 12.0, 600), lr, 12.0, 600, c.dim);
        inner.cut_top(4.0);
        ui.wavy_progress("shelf:drop:wave", inner.cut_top(15.0), frac, c.accent, c.track, true);
        let meta = if total > 0 {
            format!("{} / {}", bytes(done), bytes(total))
        } else {
            bytes(done)
        };
        let mr = inner.cut_top(14.0);
        ui.text(&fit_single_line(ui, &meta, mr.w, 10.6, 500), mr, 10.6, 500, c.faint);
    } else {
        inner.cut_top(6.0);
        for step in [
            tr("1. Scan QR to install app"),
            tr("2. Tap Install on your phone"),
            tr("3. Open once — pairs automatically"),
        ] {
            let sr = inner.cut_top(18.0);
            ui.text(&fit_single_line(ui, step, sr.w, 11.1, 500), sr, 11.1, 500, c.dim);
        }
    }

    let mut bot = inner.cut_bottom(30.0);
    let fold_r = bot.cut_right(32.0);
    ui.p.fill(fold_r, 10.0, c.well);
    ui.p.stroke(fold_r, 10.0, 1.0, c.line);
    ui.p.icon(g::FOLDER, fold_r, 14.5, c.text);
    ui.spot(fold_r, tr("Open folder"), 10.0, Act::DropOpenFolder).tip = Some(tr("Open folder").into());

    bot.cut_right(6.0);
    let addr = format!("{}:{}", st.drop.lan_ip, st.drop.port);
    ui.p.fill(bot, 10.0, c.well);
    ui.p.stroke(bot, 10.0, 1.0, c.line);
    let mut ai = bot.inset(10.0, 0.0);
    ui.p.icon(g::COPY, ai.cut_right(14.0), 12.5, c.dim);
    ai.cut_right(6.0);
    ui.text(&fit_single_line(ui, &addr, ai.w, 11.4, 600), ai, 11.4, 600, c.text);
    ui.spot(bot, tr("Copy link"), 10.0, Act::DropCopyUrl).tip = Some(st.drop.url.clone());

    if let Some(mut fr) = footer_rect {
        draw_drop_footer(ui, &mut fr);
    }
}

fn draw_incoming_card(ui: &mut Ui, card: Rect) {
    let (st, c) = (ui.st, ui.c);
    let Some((ref name, done, total)) = st.drop.incoming else { return };
    let rad = c.card_radius.clamp(14.0, 18.0);
    ui.p.fill(card, rad, c.card);
    ui.p.stroke(card, rad, 1.0, c.accent.alpha(0.55));

    let mut r = card.inset(12.0, 10.0);
    let badge = r.cut_left(38.0).center(38.0, 38.0);
    ui.p.fill(badge, 11.0, c.accent.alpha(if c.dark { 0.18 } else { 0.12 }));
    ui.p.icon(g::MOBILE, badge, 18.0, c.accent);
    r.cut_left(10.0);

    let frac = if total > 0 { (done as f32 / total as f32).clamp(0.0, 1.0) } else { -1.0 };
    let pct = if total > 0 { format!("{}%", (frac * 100.0).round() as u32) } else { "…".into() };
    let mut top = r.cut_top(18.0);
    let pw = ui.p.measure(&pct, 11.8, 700).ceil() + 4.0;
    ui.right(&pct, top.cut_right(pw), 11.8, 700, c.accent);
    if let Some((idx, cnt)) = st.drop.batch {
        let bl = format!("{idx}/{cnt}");
        let bw = (ui.p.measure(&bl, 10.4, 700).ceil() + 12.0).min(top.w);
        top.cut_right(6.0);
        let br = top.cut_right(bw).center(bw, 17.0);
        ui.p.fill(br, 8.5, c.well);
        ui.center(&bl, br, 10.4, 700, c.dim);
        top.cut_right(6.0);
    }
    ui.text(&fit_single_line(ui, name, top.w, 12.6, 700), top, 12.6, 700, c.text);

    let meta = if total > 0 {
        format!("{} / {}", bytes(done), bytes(total))
    } else {
        bytes(done)
    };
    let mr = r.cut_top(14.0);
    ui.text(&fit_single_line(ui, &meta, mr.w, 10.8, 500), mr, 10.8, 500, c.dim);

    r.cut_top(2.0);
    ui.wavy_progress("shelf:drop:incoming:wave", r.cut_top(12.0), frac, c.accent, c.track, true);
}

fn draw_drop_footer(ui: &mut Ui, fr: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.p.fill(rect(fr.x, fr.y, fr.w, 1.0), 0.0, c.line.alpha(0.65));
    fr.cut_top(8.0);
    let mut row = fr.cut_top(24.0);

    // Right-aligned crisp "Always ready" toggle pill.
    let ar_on = st.cfg.drop.always_ready;
    let ar_lbl = tr("Always ready");
    let ar_tw = ui.p.measure(ar_lbl, 10.8, 700).ceil();
    let ar_w = (ar_tw + 30.0).clamp(90.0, 138.0);
    let ar_r = row.cut_right(ar_w);
    ui.p.fill(ar_r, 12.0, if ar_on { c.good.alpha(if c.dark { 0.20 } else { 0.14 }) } else { c.well });
    ui.p.stroke(ar_r, 12.0, 1.0, if ar_on { c.good.alpha(0.55) } else { c.line });
    let mut ari = ar_r.inset(8.0, 0.0);
    let dot_r = ari.cut_left(10.0);
    ui.p.circle(dot_r.cx() - 1.0, dot_r.cy(), 3.2, if ar_on { c.good } else { c.faint });
    ari.cut_left(4.0);
    ui.text(&fit_single_line(ui, ar_lbl, ari.w + 2.0, 10.8, 700), ari, 10.8, 700, if ar_on { c.good } else { c.dim });
    let ar_spot = ui.spot(ar_r, ar_lbl, 12.0, Act::DropToggleAlwaysReady);
    ar_spot.role = Role::Toggle(ar_on);
    ar_spot.tip = Some(ar_lbl.into());

    row.cut_right(8.0);

    // Left-side paired phone chip(s) with 1-click unpair × button; row 2+ spans full footer width.
    if st.cfg.drop.paired.is_empty() {
        ui.text(&fit_single_line(ui, tr("No paired devices"), row.w, 10.8, 500), row, 10.8, 500, c.faint);
        return;
    }
    let mut cur_y = row.y;
    let mut cur_x = row.x;
    let mut max_x = row.right();
    for phone in &st.cfg.drop.paired {
        let line_w = max_x - fr.x;
        let name_budget = (line_w - 56.0).clamp(48.0, 156.0);
        let disp = fit_single_line(ui, &phone.name, name_budget, 10.8, 600);
        let chip_w = (ui.p.measure(&disp, 10.8, 600).ceil() + 56.0).clamp(74.0, line_w.max(74.0));
        if cur_x > fr.x && cur_x + chip_w > max_x {
            cur_x = fr.x;
            cur_y += 28.0;
            max_x = fr.right();
        }
        if cur_y + 24.0 > fr.bottom() + 2.0 {
            break;
        }
        let chip = rect(cur_x, cur_y, chip_w.min(max_x - cur_x), 24.0);
        ui.p.fill(chip, 12.0, c.well);
        ui.p.stroke(chip, 12.0, 1.0, c.line);
        let mut ci = chip.inset(7.0, 0.0);
        let close_r = ci.cut_right(16.0).center(16.0, 16.0);
        ci.cut_right(3.0);
        ui.p.icon(g::MOBILE, ci.cut_left(12.0), 11.5, c.accent);
        ci.cut_left(4.0);
        ui.text(&disp, ci, 10.8, 600, c.text);
        ui.p.circle(close_r.cx(), close_r.cy(), 8.0, c.raised);
        ui.p.icon(g::CLOSE, close_r, 9.0, c.dim);
        ui.spot(close_r, tr("Unpair"), 8.0, Act::DropUnpair(phone.id.clone())).tip =
            Some(format!("{} {}", tr("Unpair"), phone.name));
        cur_x += chip.w + 6.0;
    }
}

fn draw_empty_drop_zone(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let rad = c.card_radius.clamp(14.0, 18.0);
    let bg = if st.drag_over_shelf {
        c.accent.alpha(if c.dark { 0.12 } else { 0.08 })
    } else {
        c.card.alpha(if c.dark { 0.72 } else { 0.88 })
    };
    let rim = if st.drag_over_shelf { c.accent.alpha(0.75) } else { c.line };
    ui.p.fill(r, rad, bg);
    ui.p.stroke(r, rad, if st.drag_over_shelf { 1.5 } else { 1.0 }, rim);

    let badge = rect(r.cx() - 27.0, r.y + 24.0, 54.0, 54.0);
    ui.p.fill(badge, 17.0, c.accent.alpha(if c.dark { 0.18 } else { 0.12 }));
    ui.p.icon(g::SHELF, badge, 26.0, c.accent);

    ui.center(tr("Drop files here"), rect(r.x + 16.0, badge.bottom() + 14.0, r.w - 32.0, 22.0), 15.0, 700, c.text);
    let sub_r = rect(r.x + 22.0, badge.bottom() + 38.0, r.w - 44.0, 44.0);
    ui.p.text(
        tr("Drag files here to carry them across apps and spaces"),
        sub_r,
        TextStyle { size: 12.2, weight: 500, align: Align::Center, color: c.dim, wrap: true },
    );
}

fn draw_drag_all_cta(ui: &mut Ui, r: Rect, count: usize) {
    let c = ui.c;
    let rad = (r.h * 0.5).min(c.control_radius.max(13.0));
    ui.p.fill(r, rad, c.accent);

    let lbl = tr("Drag all");
    let cnt = count.to_string();
    let lbl_w = ui.p.measure(lbl, 13.5, 700).ceil() + 4.0;
    let cnt_w = (ui.p.measure(&cnt, 11.5, 700).ceil() + 14.0).max(24.0);
    let icon_w = 18.0;
    let gap_1 = 6.0;
    let gap_2 = 8.0;
    let total_w = (icon_w + gap_1 + lbl_w + gap_2 + cnt_w).min(r.w - 20.0);
    let x0 = r.cx() - total_w * 0.5;
    let mid_y = r.cy();

    ui.p.icon(g::DRAG, rect(x0, mid_y - 10.0, icon_w, 20.0), 16.5, c.on_accent);
    let text_x = x0 + icon_w + gap_1;
    let text_w = lbl_w.min((total_w - icon_w - gap_1 - gap_2 - cnt_w).max(20.0));
    ui.text(lbl, rect(text_x, mid_y - 10.0, text_w, 20.0), 13.5, 700, c.on_accent);
    let pill_x = text_x + text_w + gap_2;
    let pill = rect(pill_x, mid_y - 10.0, cnt_w, 20.0);
    ui.p.fill(pill, 10.0, c.on_accent.alpha(0.20));
    ui.center(&cnt, pill, 11.5, 700, c.on_accent);

    let tip = format!("{lbl} ({})", plural(count as u64, "file", "files"));
    ui.spot(r, lbl, rad, Act::ShelfDragAll).tip = Some(tip);
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    if st.shelf.is_empty() {
        return;
    }
    let mut a = ui.p.area();
    let rad = c.card_radius.clamp(12.0, 15.0);

    for (idx, item) in st.shelf.iter().enumerate() {
        let h = item_row_h(item);
        let slot = a.cut_top(h + ROW_GAP);
        let card = rect(slot.x, slot.y, slot.w, h);
        draw_shelf_row(ui, card, rad, item);
        if idx + 1 < st.shelf.len() {
            ui.section_break(card.bottom() + ROW_GAP * 0.5);
        }
    }
}

fn draw_shelf_row(ui: &mut Ui, card: Rect, rad: f32, item: &ShelfItem) {
    let (st, c) = (ui.st, ui.c);
    let img_ops = is_image_item(item);
    ui.p.fill(card, rad, c.card);
    ui.p.stroke(card, rad, 1.0, c.line.alpha(if c.dark { 0.45 } else { 0.65 }));

    // Primary full-card drag spot FIRST so nested Copy / Open / Remove & quick-action spots emitted AFTER win `.rposition`!
    let row_spot = ui.spot(card, &item.name, rad, Act::ShelfDragItem(item.id));
    row_spot.tip = Some(item.name.clone());

    let mut box_r = card.inset(9.0, 8.0);
    let mut r = if img_ops { box_r.cut_top(42.0) } else { box_r };

    // Subtle 6-dot drag-out grip handle.
    let grip = r.cut_left(14.0);
    ui.p.icon(g::DRAG, grip, 14.5, c.faint);
    r.cut_left(5.0);

    // Real shell icon (26×26 DIP inside a soft 36×36 DIP well) or crisp Coolicon fallback.
    let icon_well = r.cut_left(36.0).center(36.0, 36.0);
    let shell_bmp = item.path.as_ref().and_then(|p| st.shelf_icon(&p.to_string_lossy()));
    if let Some(bmp) = shell_bmp {
        ui.p.fill(icon_well, 10.0, c.well);
        ui.p.image_fit(&bmp, icon_well.center(26.0, 26.0), 1.0);
    } else {
        let (gl, tint) = fallback_glyph(item, c.accent, c.warn);
        ui.p.fill(icon_well, 10.0, tint.alpha(if c.dark { 0.16 } else { 0.12 }));
        ui.p.icon(gl, icon_well, 18.0, tint);
    }
    r.cut_left(10.0);

    // Right compact circular action buttons: Copy, Open, Remove (26×26 DIP each).
    let btn_sz = 26.0;
    let btn_gap = 4.0;
    let rem_r = r.cut_right(btn_sz).center(btn_sz, btn_sz);
    r.cut_right(btn_gap);
    let open_r = r.cut_right(btn_sz).center(btn_sz, btn_sz);
    r.cut_right(btn_gap);
    let copy_r = r.cut_right(btn_sz).center(btn_sz, btn_sz);
    r.cut_right(8.0);

    // Center: bold clipped single-line filename + concise dim metadata.
    let name_line = fit_single_line(ui, &item.name, r.w, 13.4, 700);
    let meta_raw = format_meta(item);
    let meta_line = fit_single_line(ui, &meta_raw, r.w, 11.4, 500);
    ui.text(&name_line, rect(r.x, r.y + 2.0, r.w, 19.0), 13.4, 700, c.text);
    ui.text(&meta_line, rect(r.x, r.y + 21.0, r.w, 16.0), 11.4, 500, c.dim);

    // Action spots & crisp glyphs emitted AFTER row_spot for reliable 1st-click targeting.
    draw_row_action(ui, copy_r, g::COPY, tr("Copy"), c.dim, Act::ShelfCopy(item.id));
    draw_row_action(ui, open_r, g::EXTERNAL, tr("Open"), c.dim, Act::ShelfOpen(item.id));
    draw_row_action(ui, rem_r, g::CLOSE, tr("Remove"), c.dim, Act::ShelfRemove(item.id));

    // Understated micro-action pills for supported images: 2 target formats + Compress + Strip EXIF.
    if img_ops {
        box_r.cut_top(6.0);
        let ops_row = box_r.cut_top(24.0);
        let ext_low = item.ext.to_ascii_lowercase();
        let mut pills: Vec<(&str, Act)> = Vec::with_capacity(4);
        let formats = [
            ("png", "PNG", ImageFormat::Png),
            ("jpg", "JPG", ImageFormat::Jpg),
            ("webp", "WebP", ImageFormat::Webp),
        ];
        for (ext_k, lbl, fmt) in formats {
            let matches_src = ext_low == ext_k || (ext_k == "jpg" && ext_low == "jpeg");
            if !matches_src && pills.len() < 2 {
                pills.push((lbl, Act::ShelfConvertImage(item.id, fmt)));
            }
        }
        pills.push((tr("Compress"), Act::ShelfCompressImage(item.id)));
        pills.push((tr("Strip EXIF"), Act::ShelfStripExif(item.id)));

        let mut x = ops_row.x + 19.0;
        for (lbl, act) in pills {
            let rem = ops_row.right() - x;
            let w = ui.p.measure(lbl, 10.6, 600).ceil() + 18.0;
            if w > rem {
                break;
            }
            let pr = rect(x, ops_row.y, w, 22.0);
            ui.p.fill(pr, 11.0, c.raised);
            ui.p.stroke(pr, 11.0, 1.0, c.line);
            ui.center(lbl, pr, 10.6, 600, c.text);
            ui.spot(pr, lbl, 11.0, act);
            x += w + 5.0;
        }
    }
}

fn draw_row_action(ui: &mut Ui, r: Rect, glyph: char, label: &'static str, fg: Color, act: Act) {
    let c = ui.c;
    ui.p.circle(r.cx(), r.cy(), r.w * 0.5, c.well);
    ui.p.icon(glyph, r, 13.0, fg);
    ui.spot(r, label, r.w * 0.5, act).tip = Some(label.into());
}

fn fallback_glyph(item: &ShelfItem, accent: Color, warn: Color) -> (char, Color) {
    if item.is_dir {
        return (g::FOLDER, warn);
    }
    if item.url.is_some() {
        return if item.ext.eq_ignore_ascii_case("url") {
            (g::LINK, accent)
        } else {
            (g::TEXT, accent)
        };
    }
    match item.ext.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" => (g::PICTURE, accent),
        "mp4" | "mkv" | "mov" | "webm" | "avi" => (g::VIDEO, accent),
        "rs" | "ts" | "tsx" | "js" | "py" | "json" | "toml" | "html" | "css" | "md" => (g::CODE, accent),
        _ => (g::FILE, accent),
    }
}

fn format_meta(item: &ShelfItem) -> String {
    if item.is_dir {
        return if item.is_remote {
            format!("{} · {}", tr("Folder"), tr("Network"))
        } else {
            tr("Folder").to_string()
        };
    }
    if item.url.is_some() {
        return if item.ext.eq_ignore_ascii_case("url") {
            tr("Link").to_string()
        } else {
            bytes(item.size)
        };
    }
    if item.is_remote {
        return if item.ext.is_empty() {
            tr("Network").to_string()
        } else {
            format!("{} · {}", tr("Network"), item.ext.to_ascii_uppercase())
        };
    }
    let ext = item.ext.trim();
    if item.size > 0 && !ext.is_empty() {
        format!("{} · {}", bytes(item.size), ext.to_ascii_uppercase())
    } else if item.size > 0 {
        bytes(item.size)
    } else if !ext.is_empty() {
        ext.to_ascii_uppercase()
    } else {
        tr("File").to_string()
    }
}

fn fit_single_line(ui: &Ui, text: &str, max_w: f32, size: f32, weight: u16) -> String {
    if max_w <= 6.0 || text.is_empty() {
        return String::new();
    }
    if ui.p.measure(text, size, weight) <= max_w - 1.5 {
        return text.to_string();
    }
    let ell = "…";
    let ell_w = ui.p.measure(ell, size, weight);
    let budget = (max_w - ell_w - 2.0).max(0.0);
    let mut cut = 0usize;
    for (idx, ch) in text.char_indices() {
        let end = idx + ch.len_utf8();
        if ui.p.measure(&text[..end], size, weight) <= budget {
            cut = end;
        } else {
            break;
        }
    }
    if cut == 0 {
        ell.to_string()
    } else {
        format!("{}…", text[..cut].trim_end())
    }
}

const PREVIEW_W: f32 = 300.0;
const PREVIEW_PAD: f32 = 10.0;
const PREVIEW_FOOT: f32 = 42.0;

/// Compact rounded-square preview dimensions for `What::DropPreview` morphing from `Island::Pill`.
pub fn drop_preview_size(st: &State) -> (f32, f32) {
    let Some(ref p) = st.drop_preview else {
        return (PREVIEW_W, 146.0);
    };
    match &p.kind {
        DropPreviewKind::Image(_) => (PREVIEW_W, 256.0),
        DropPreviewKind::File { .. } => (PREVIEW_W, 170.0),
        DropPreviewKind::Text(_) => (PREVIEW_W, 146.0),
    }
}

fn draw_drop_badge(ui: &Ui, well: Rect, dark_backdrop: bool) {
    let c = ui.c;
    let lbl = "Drop";
    let bw = (ui.p.measure(lbl, 10.4, 700).ceil() + 30.0).clamp(54.0, 80.0);
    let badge = rect(well.x + 9.0, well.y + 9.0, bw, 22.0);
    let (bg, fg, rim) = if dark_backdrop {
        (Color::BLACK.alpha(0.62), Color::WHITE, Color::WHITE.alpha(0.18))
    } else {
        (c.card.alpha(if c.dark { 0.92 } else { 0.96 }), c.text, c.line)
    };
    ui.p.fill(badge, 11.0, bg);
    ui.p.stroke(badge, 11.0, 1.0, rim);
    let mut bi = badge.inset(7.0, 0.0);
    ui.p.icon(g::MOBILE, bi.cut_left(12.0), 11.0, fg);
    bi.cut_left(4.0);
    ui.text(lbl, bi, 10.4, 700, fg);
}

/// Draw the received-content preview square (`What::DropPreview`) morphing out of the main bar pill.
pub fn draw_drop_preview(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(preview) = st.drop_preview.clone() else { return };
    ui.out.entrance = Some(Entrance::card(0));

    let mut a = ui.p.area().inset(PREVIEW_PAD, PREVIEW_PAD);
    match &preview.kind {
        DropPreviewKind::Image(path) => {
            let mut foot = a.cut_bottom(PREVIEW_FOOT);
            a.cut_bottom(8.0);
            ui.p.fill(a, 18.0, c.well);

            let bmp = st
                .icon(&format!("{}{path}", crate::icons::BIG))
                .or_else(|| st.icon(&format!("preview:{path}")));
            let has_img = if let Some(b) = bmp {
                let (bw, bh) = (b.w as f32, b.h as f32);
                let k = (a.w / bw.max(1.0)).min(a.h / bh.max(1.0)).min(2.0);
                let r = a.center(bw * k, bh * k);
                let r_rad = if r.w > a.w - 2.0 && r.h > a.h - 2.0 { 18.0 } else { 10.0 };
                ui.p.image(&b, r, r_rad, 1.0);
                true
            } else {
                let icon_box = a.center(48.0, 48.0);
                ui.p.fill(icon_box, 14.0, c.card);
                ui.p.icon(g::PICTURE, icon_box, 24.0, c.dim);
                false
            };
            ui.p.stroke(a, 18.0, 1.0, c.line.alpha(if c.dark { 0.55 } else { 0.70 }));
            draw_drop_badge(ui, a, has_img);

            let click_act = preview
                .shelf_id
                .map(Act::ShelfOpen)
                .unwrap_or_else(|| Act::Url(path.clone()));
            let img_spot = ui.spot(a, &preview.name, 18.0, click_act);
            img_spot.glow = None;
            img_spot.tip = Some(tr("Open").into());

            for (glyph, label, act) in [
                (g::SHELF, tr("File Shelf"), Act::OpenShelf),
                (g::FOLDER, tr("Show in folder"), Act::Reveal(path.clone())),
                (g::EXTERNAL, tr("Open"), Act::Url(path.clone())),
            ] {
                let br = foot.cut_right(34.0).center(32.0, 32.0);
                ui.p.circle(br.cx(), br.cy(), 16.0, c.well);
                ui.icon_button(br, glyph, label, act).tip = Some(label.into());
            }
            foot.cut_left(6.0);
            foot.cut_right(6.0);
            let title = fit_single_line(ui, &preview.name, foot.w, 12.6, 700);
            let meta = if preview.size > 0 { bytes(preview.size) } else { "Drop".into() };
            ui.text(&title, rect(foot.x, foot.y + 3.0, foot.w, 18.0), 12.6, 700, c.text);
            ui.text(&fit_single_line(ui, &meta, foot.w, 11.2, 500), rect(foot.x, foot.y + 21.0, foot.w, 16.0), 11.2, 500, c.dim);
        }
        DropPreviewKind::File { path, count } => {
            let mut foot = a.cut_bottom(PREVIEW_FOOT);
            a.cut_bottom(8.0);
            ui.p.fill(a, 16.0, c.well);
            ui.p.stroke(a, 16.0, 1.0, c.line.alpha(if c.dark { 0.55 } else { 0.70 }));
            draw_drop_badge(ui, a, false);

            let mut row = a.inset(14.0, 10.0);
            row.cut_top(28.0);
            let tile = row.cut_left(52.0).center(52.0, 52.0);
            if let Some(bmp) = st.shelf_icon(path) {
                ui.p.fill(tile, 13.0, c.card);
                ui.p.image_fit(&bmp, tile.center(32.0, 32.0), 1.0);
            } else {
                ui.p.fill(tile, 13.0, c.card);
                ui.p.icon(g::FILE, tile, 24.0, c.text);
            }
            row.cut_left(12.0);

            let heading = if *count > 1 {
                plural(*count as u64, "file received", "files received")
            } else {
                preview.name.clone()
            };
            let sub = if preview.size > 0 {
                if *count > 1 {
                    format!("{} · {}", preview.name, bytes(preview.size))
                } else {
                    bytes(preview.size)
                }
            } else {
                tr("Received").to_string()
            };
            let mid_y = tile.cy();
            ui.text(&fit_single_line(ui, &heading, row.w, 13.4, 700), rect(row.x, mid_y - 18.0, row.w, 19.0), 13.4, 700, c.text);
            ui.text(&fit_single_line(ui, &sub, row.w, 11.4, 500), rect(row.x, mid_y + 2.0, row.w, 16.0), 11.4, 500, c.dim);

            let card_act = preview
                .shelf_id
                .map(Act::ShelfOpen)
                .unwrap_or_else(|| Act::Url(path.clone()));
            let card_spot = ui.spot(a, &heading, 16.0, card_act);
            card_spot.glow = None;
            card_spot.tip = Some(tr("Open").into());

            for (glyph, label, act) in [
                (g::SHELF, tr("File Shelf"), Act::OpenShelf),
                (g::FOLDER, tr("Show in folder"), Act::Reveal(path.clone())),
                (g::EXTERNAL, tr("Open"), Act::Url(path.clone())),
            ] {
                let br = foot.cut_right(34.0).center(32.0, 32.0);
                ui.p.circle(br.cx(), br.cy(), 16.0, c.well);
                ui.icon_button(br, glyph, label, act).tip = Some(label.into());
            }
            foot.cut_left(6.0);
            foot.cut_right(6.0);
            let f_lbl = tr("Received");
            ui.p.icon(g::CHECK, foot.cut_left(16.0), 14.0, c.good);
            foot.cut_left(6.0);
            ui.text(&fit_single_line(ui, f_lbl, foot.w, 12.2, 600), foot, 12.2, 600, c.dim);
        }
        DropPreviewKind::Text(text) => {
            let mut foot = a.cut_bottom(38.0);
            a.cut_bottom(8.0);
            ui.p.fill(a, 16.0, c.well);
            ui.p.stroke(a, 16.0, 1.0, c.line.alpha(if c.dark { 0.55 } else { 0.70 }));

            let quote_r = a.inset(12.0, 10.0);
            let clipped: String = if text.chars().count() > 140 {
                format!("{}…", text.chars().take(139).collect::<String>().trim_end())
            } else {
                text.clone()
            };
            ui.p.text(
                &clipped,
                quote_r,
                TextStyle { size: 12.2, weight: 500, align: Align::Left, color: c.text, wrap: true },
            );

            let trimmed = text.trim();
            let is_url = trimmed.starts_with("http://") || trimmed.starts_with("https://");
            if is_url {
                let br = foot.cut_right(34.0).center(32.0, 32.0);
                ui.p.circle(br.cx(), br.cy(), 16.0, c.well);
                ui.icon_button(br, g::EXTERNAL, tr("Open link"), Act::Url(trimmed.to_string()))
                    .tip = Some(tr("Open link").into());
            }
            let cp = foot.cut_right(34.0).center(32.0, 32.0);
            ui.p.circle(cp.cx(), cp.cy(), 16.0, c.well);
            ui.icon_button(cp, g::COPY, tr("Copy"), Act::Copy(text.clone()))
                .tip = Some(tr("Copy").into());

            foot.cut_left(4.0);
            foot.cut_right(6.0);
            ui.p.icon(g::CHECK, foot.cut_left(16.0), 14.0, c.good);
            foot.cut_left(6.0);
            let sub = tr("Text copied from phone");
            ui.text(&fit_single_line(ui, sub, foot.w, 11.6, 600), foot, 11.6, 600, c.dim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_panel_fits_empty_and_populated_and_routes_row_actions_above_drag() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let gfx = lumo_compose::Gfx::new().unwrap();
        let ctx = Ctx { apps: 6, monitor: 0, w: 1366.0, h: 768.0 };

        let mut st = State::new(Default::default(), look);
        let (ew, eh) = size(&st, ctx);
        assert!(ew <= ctx.w && eh <= ctx.h);
        gfx.offscreen(ew.ceil() as u32, eh.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, ew, eh), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                assert!(ui.out.body.is_none());
            })
        })
        .unwrap();

        let now = std::time::Instant::now();
        st.shelf.push(ShelfItem {
            id: 11,
            path: Some(std::path::PathBuf::from(r"C:\Users\Ada\Documents\Very-Long-Quarterly-Design-Specification-2026.pdf")),
            url: None,
            name: "Very-Long-Quarterly-Design-Specification-2026.pdf".into(),
            size: 2_480_128,
            is_dir: false,
            is_remote: false,
            ext: "pdf".into(),
            added_at: now,
        });
        st.shelf.push(ShelfItem {
            id: 12,
            path: Some(std::path::PathBuf::from(r"C:\Users\Ada\Pictures\hero.png")),
            url: None,
            name: "hero.png".into(),
            size: 1_240_000,
            is_dir: false,
            is_remote: false,
            ext: "png".into(),
            added_at: now,
        });
        st.drag_over_shelf = true;
        st.cfg.drop.always_ready = true;
        st.cfg.drop.paired.push(lumo_core::config::PairedPhone {
            id: "0123456789abcdef".into(),
            name: "Pixel 9 Pro".into(),
            token: "0123456789abcdef0123456789abcdef".into(),
            added_at: 1_767_225_600,
        });
        let url = "http://192.168.1.42:48321/?t=a9f3c2".to_string();
        st.drop = DropState {
            active: true,
            qr: lumo_core::qr::QrCode::encode(url.as_bytes()),
            url,
            pin: "a9f3c2".into(),
            lan_ip: "192.168.1.42".into(),
            port: 48321,
            incoming: Some(("photo.jpg".into(), 50, 100)),
            batch: Some((2, 4)),
            last_received: None,
            received_count: 1,
            error: None,
        };
        let (pw, ph) = size(&st, ctx);
        assert!(pw <= ctx.w && ph <= ctx.h);
        gfx.offscreen(pw.ceil() as u32, ph.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, pw, ph), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::DropToggleAlwaysReady)));
                assert!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::DropUnpair(id) if id == "0123456789abcdef")));
                assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::ShelfDragAll)));
                assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::ShelfZipAll)));
                assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::ShelfClear)));
                let (body_r, body_h) = ui.out.body.expect("populated shelf declares scrollable body");
                assert!(body_h >= ROW_H + IMG_ROW_H);
                p.inner(rect(body_r.x, body_r.y, body_r.w, body_h), |p| {
                    let mut bui = Ui::new(p, &st, ctx);
                    body(&mut bui);
                    let drag_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::ShelfDragItem(11))).expect("row drag spot");
                    let copy_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::ShelfCopy(11))).expect("copy spot");
                    let open_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::ShelfOpen(11))).expect("open spot");
                    let rem_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::ShelfRemove(11))).expect("remove spot");
                    assert!(drag_idx < copy_idx && drag_idx < open_idx && drag_idx < rem_idx);
                    assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::ShelfCompressImage(12))));
                    assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::ShelfStripExif(12))));
                });
            })
        })
        .unwrap();

        // Received-content preview square renders cleanly for Image, File(s), and Text/URL arrivals.
        for kind in [
            DropPreviewKind::Image(r"C:\Users\Ada\Pictures\hero.png".into()),
            DropPreviewKind::File { path: r"C:\Users\Ada\Documents\Q3-Roadmap.pdf".into(), count: 2 },
            DropPreviewKind::Text("https://github.com/MAGEXE1000/lumo".into()),
        ] {
            st.drop_preview = Some(DropPreview {
                name: "hero.png".into(),
                size: 1_240_000,
                kind,
                shelf_id: Some(12),
                shown_at: now,
            });
            let (dw, dh) = drop_preview_size(&st);
            assert!(dw <= 320.0 && dh <= 280.0);
            gfx.offscreen(dw.ceil() as u32, dh.ceil() as u32, 1.5, |p| {
                p.inner(rect(0.0, 0.0, dw, dh), |p| {
                    let mut pui = Ui::new(p, &st, ctx);
                    draw_drop_preview(&mut pui);
                    assert!(!pui.out.spots.is_empty());
                })
            })
            .unwrap();
        }
    }
}
