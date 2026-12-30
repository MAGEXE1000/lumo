//! Drag-and-drop File Shelf (`What::Shelf`): carry files, folders & links across Spaces and apps,
//! drag single items or every held item straight out into File Explorer, Discord, browsers, or VS Code.
use crate::state::*;
use crate::ui::*;
use lumo_compose::{Align, TextStyle};
use lumo_core::color::Color;
use lumo_core::i18n::{plural, tr};
use lumo_core::{rect, Rect};

const W: f32 = 396.0;
const PAD: f32 = 16.0;
const HEAD_H: f32 = 36.0;
const DROP_BANNER_H: f32 = 42.0;
const ROW_H: f32 = 58.0;
const ROW_GAP: f32 = 6.0;
const FOOT_H: f32 = 42.0;
const EMPTY_BODY_H: f32 = 176.0;

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let banner = if st.drag_over_shelf { DROP_BANNER_H + 10.0 } else { 0.0 };
    let h = if st.shelf.is_empty() {
        PAD + HEAD_H + 12.0 + banner + EMPTY_BODY_H + PAD
    } else {
        let rows_h = (st.shelf.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP).clamp(ROW_H, 316.0);
        PAD + HEAD_H + 12.0 + banner + rows_h + 12.0 + FOOT_H + PAD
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

    if st.can_go_back() {
        let back = head.cut_left(32.0).center(30.0, 30.0);
        ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
        ui.p.icon(g::LEFT, back, 15.0, c.text);
        ui.spot(back, tr("Back"), 15.0, Act::PanelBack).tip = Some(tr("Back").into());
        head.cut_left(8.0);
    }

    let icon_badge = head.cut_left(32.0).center(32.0, 32.0);
    ui.p.fill(icon_badge, 10.0, c.accent.alpha(if c.dark { 0.20 } else { 0.14 }));
    ui.p.icon(g::SHELF, icon_badge, 17.0, c.accent);
    head.cut_left(10.0);

    if !st.shelf.is_empty() {
        let clr_lbl = tr("Clear all");
        let clr_w = (ui.p.measure(clr_lbl, 11.8, 700).ceil() + 22.0).clamp(62.0, 128.0);
        let clr_r = head.cut_right(clr_w).center(clr_w, 28.0);
        ui.p.fill(clr_r, 14.0, c.card);
        ui.center(clr_lbl, clr_r, 11.8, 600, c.dim);
        ui.spot(clr_r, clr_lbl, 14.0, Act::ShelfClear).tip = Some(clr_lbl.into());
        head.cut_right(8.0);
    }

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

    // Footer CTA: full-width primary accent pill `Drag all` with grip icon + count badge.
    let foot = a.cut_bottom(FOOT_H);
    ui.section_break(a.bottom() - 6.0);
    a.cut_bottom(12.0);
    draw_drag_all_cta(ui, foot, st.shelf.len());

    // Scrollable body for all held shelf items.
    let total_h = (st.shelf.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP + 4.0).max(a.h);
    ui.out.body = Some((a, total_h));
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

    for item in &st.shelf {
        let slot = a.cut_top(ROW_H + ROW_GAP);
        let card = rect(slot.x, slot.y, slot.w, ROW_H);
        draw_shelf_row(ui, card, rad, item);
    }
}

fn draw_shelf_row(ui: &mut Ui, card: Rect, rad: f32, item: &ShelfItem) {
    let (st, c) = (ui.st, ui.c);
    ui.p.fill(card, rad, c.card);
    ui.p.stroke(card, rad, 1.0, c.line.alpha(if c.dark { 0.45 } else { 0.65 }));

    // Primary full-card drag spot FIRST so nested Copy / Open / Remove spots emitted AFTER win `.rposition`!
    let row_spot = ui.spot(card, &item.name, rad, Act::ShelfDragItem(item.id));
    row_spot.tip = Some(item.name.clone());

    let mut r = card.inset(9.0, 8.0);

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
    ui.text(&name_line, rect(r.x, r.y + 3.0, r.w, 19.0), 13.4, 700, c.text);
    ui.text(&meta_line, rect(r.x, r.y + 22.0, r.w, 16.0), 11.4, 500, c.dim);

    // Action spots & crisp glyphs emitted AFTER row_spot for reliable 1st-click targeting.
    draw_row_action(ui, copy_r, g::COPY, tr("Copy"), c.dim, Act::ShelfCopy(item.id));
    draw_row_action(ui, open_r, g::EXTERNAL, tr("Open"), c.dim, Act::ShelfOpen(item.id));
    draw_row_action(ui, rem_r, g::CLOSE, tr("Remove"), c.dim, Act::ShelfRemove(item.id));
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

        // 1. Empty shelf renders cleanly with zero overflow.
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

        // 2. Populated shelf emits row drag spot FIRST and Copy/Open/Remove spots AFTER so `.rposition` wins!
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
        st.drag_over_shelf = true;
        let (pw, ph) = size(&st, ctx);
        assert!(pw <= ctx.w && ph <= ctx.h);
        gfx.offscreen(pw.ceil() as u32, ph.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, pw, ph), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::ShelfDragAll)));
                assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::ShelfClear)));
                let (body_r, body_h) = ui.out.body.expect("populated shelf declares scrollable body");
                assert!(body_h >= ROW_H);
                p.inner(rect(body_r.x, body_r.y, body_r.w, body_h), |p| {
                    let mut bui = Ui::new(p, &st, ctx);
                    body(&mut bui);
                    let drag_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::ShelfDragItem(11))).expect("row drag spot");
                    let copy_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::ShelfCopy(11))).expect("copy spot");
                    let open_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::ShelfOpen(11))).expect("open spot");
                    let rem_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::ShelfRemove(11))).expect("remove spot");
                    assert!(drag_idx < copy_idx && drag_idx < open_idx && drag_idx < rem_idx);
                });
            })
        })
        .unwrap();
    }
}
