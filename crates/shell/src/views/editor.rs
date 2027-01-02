//! Native post-screenshot annotation editor (`What::ShotEditor`):
//! Pen, Highlighter, Arrow, Rectangle, Redact Blur, Inline Text, and Crop — rendered in Lumo's
//! flagship dark-glass language with generous breathing room, crisp Direct2D rendering,
//! Undo/Redo, Copy, Save, and File Shelf handoff.
use crate::state::*;
use crate::ui::*;
use lumo_compose::{Align, TextStyle};
use lumo_core::annotate::{Annotation, AnnotationKind, AnnotationTool};
use lumo_core::color::{rgb, Color};
use lumo_core::config::ShotQuality;
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};

const PAD: f32 = 18.0;
const TOP_H: f32 = 48.0;
const SUB_H: f32 = 40.0;
const BOT_H: f32 = 34.0;
const GAP: f32 = 12.0;

const SWATCHES: &[(&str, u32)] = &[
    ("White", 0xFFFF_FFFF),
    ("Red", 0xFFFF_453A),
    ("Amber", 0xFFFF_9F0A),
    ("Green", 0xFF30_D158),
    ("Sky", 0xFF38_BDF8),
    ("Ink", 0xFF11_1114),
];

const THICKNESSES: &[(&str, f32)] = &[
    ("S", 2.2),
    ("M", 4.0),
    ("L", 7.0),
];

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let max_w = (ctx.w - 40.0).clamp(720.0, 1200.0);
    let max_h = (ctx.h - 68.0).clamp(480.0, 820.0);
    let chrome_h = PAD * 2.0 + TOP_H + 10.0 + SUB_H + GAP + GAP + BOT_H;
    let avail_w = (max_w - PAD * 2.0).max(480.0);
    let avail_h = (max_h - chrome_h).max(260.0);

    let (img_w, img_h) = st
        .editor
        .bitmap
        .as_ref()
        .map(|b| (b.w.max(1) as f32, b.h.max(1) as f32))
        .or_else(|| st.editor.pixels.as_ref().map(|p| (p.w.max(1) as f32, p.h.max(1) as f32)))
        .unwrap_or((1280.0, 720.0));

    let k = (avail_w / img_w).min(avail_h / img_h).min(1.0);
    let cw = (img_w * k).clamp(660.0_f32.min(avail_w), avail_w).round();
    let ch = (img_h * k).clamp(320.0_f32.min(avail_h), avail_h).round();
    ((cw + PAD * 2.0).min(max_w), (ch + chrome_h).min(max_h))
}

#[inline]
fn argb_color(argb: u32) -> Color {
    let a = ((argb >> 24) & 0xFF) as f32 / 255.0;
    let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
    let b = (argb & 0xFF) as f32 / 255.0;
    Color { r, g, b, a: if a <= 0.0 { 1.0 } else { a } }
}

fn quality_badge(q: ShotQuality) -> &'static str {
    match q {
        ShotQuality::Lossless => "Lossless PNG",
        ShotQuality::High => "High JPEG",
        ShotQuality::Balanced => "Balanced JPEG",
        ShotQuality::Compact => "Compact JPEG",
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    // Row 1: Spacious floating obsidian toolbar — 7 tool pills on left, Copy / Save / Shelf / Close on right.
    let top = a.cut_top(TOP_H);
    a.cut_top(10.0);
    ui.p.fill(top, 16.0, c.card);
    ui.p.stroke(top, 16.0, 1.0, c.line.alpha(if c.dark { 0.72 } else { 0.85 }));
    let mut ti = top.inset(8.0, 6.0);

    // Right-side primary & secondary CTAs (`34px` tall, generous typography).
    let close_r = ti.cut_right(34.0).center(34.0, 34.0);
    ui.p.circle(close_r.cx(), close_r.cy(), 17.0, c.well);
    ui.p.icon(g::CLOSE, close_r, 14.0, c.dim);
    ui.spot(close_r, tr("Close"), 17.0, Act::Close).tip = Some(tr("Close").into());
    ti.cut_right(8.0);

    let shelf_lbl = tr("Shelf");
    let shelf_w = (ui.p.measure(shelf_lbl, 12.5, 700).ceil() + 50.0).clamp(84.0, 124.0);
    let shelf_r = ti.cut_right(shelf_w).center(shelf_w, 34.0);
    draw_toolbar_cta(ui, shelf_r, g::SHELF, shelf_lbl, false, Act::EditorToShelf);
    ti.cut_right(7.0);

    let save_lbl = tr("Save");
    let save_w = (ui.p.measure(save_lbl, 12.5, 700).ceil() + 50.0).clamp(82.0, 122.0);
    let save_r = ti.cut_right(save_w).center(save_w, 34.0);
    draw_toolbar_cta(ui, save_r, g::DOWNLOAD, save_lbl, false, Act::EditorSave);
    ti.cut_right(7.0);

    let copy_lbl = tr("Copy");
    let copy_w = (ui.p.measure(copy_lbl, 12.5, 700).ceil() + 50.0).clamp(84.0, 122.0);
    let copy_r = ti.cut_right(copy_w).center(copy_w, 34.0);
    draw_toolbar_cta(ui, copy_r, g::COPY, copy_lbl, true, Act::EditorCopy);
    ti.cut_right(12.0);

    // Subtle hairline separator between tools and export CTAs.
    let div_x = ti.right();
    ui.p.fill(rect(div_x, ti.y + 6.0, 1.0, ti.h - 12.0), 0.0, c.line.alpha(0.75));
    ti.cut_right(12.0);

    // Left: 7 spacious `36px`-tall annotation tool pills (labels shown whenever all fit comfortably).
    let tools: [(AnnotationTool, char, &str); 7] = [
        (AnnotationTool::Pen, g::PENCIL, "Pen"),
        (AnnotationTool::Highlighter, g::BRUSH, "Highlight"),
        (AnnotationTool::Arrow, g::EXTERNAL, "Arrow"),
        (AnnotationTool::Rect, g::SQUARE, "Rect"),
        (AnnotationTool::Blur, g::EYE_OFF, "Blur"),
        (AnnotationTool::Text, g::TEXT, "Text"),
        (AnnotationTool::Crop, g::SNIP, "Crop"),
    ];
    let total_labeled_w: f32 = tools
        .iter()
        .map(|(_, _, lbl)| (ui.p.measure(lbl, 12.2, 600).ceil() + 40.0).clamp(62.0, 96.0) + 5.0)
        .sum();
    let show_lbl = ti.w >= total_labeled_w;
    for (tool, glyph, label) in tools {
        let on = st.editor.tool == tool;
        let btn_w = if show_lbl {
            (ui.p.measure(label, 12.2, 600).ceil() + 40.0).clamp(62.0, 96.0)
        } else {
            36.0
        };
        if ti.w < btn_w {
            break;
        }
        let br = ti.cut_left(btn_w).center(btn_w, 36.0);
        ui.p.fill(br, 11.0, if on { c.accent } else { c.well.alpha(0.55) });
        let fg = if on { c.on_accent } else { c.text };
        if show_lbl {
            let mut bi = br.inset(11.0, 0.0);
            ui.p.icon(glyph, bi.cut_left(15.0), 15.0, fg);
            bi.cut_left(5.0);
            ui.text(label, bi, 12.2, if on { 700 } else { 600 }, fg);
        } else {
            ui.p.icon(glyph, br, 16.0, fg);
        }
        let s = ui.spot(br, label, 11.0, Act::EditorTool(tool));
        s.role = Role::Toggle(on);
        s.tip = Some(label.into());
        ti.cut_left(5.0);
    }

    // Row 2: Refined options rail — Swatches (`26px` hit, `9px` dot) + S/M/L segmented pill + Undo / Redo / Clear.
    let sub = a.cut_top(SUB_H);
    a.cut_top(GAP);
    ui.p.fill(sub, 14.0, c.well);
    ui.p.stroke(sub, 14.0, 1.0, c.line.alpha(0.65));
    let mut si = sub.inset(10.0, 5.0);

    // Right: Clear + Redo + Undo.
    let clear_lbl = tr("Clear");
    let clear_w = (ui.p.measure(clear_lbl, 11.8, 600).ceil() + 24.0).clamp(62.0, 96.0);
    let clear_r = si.cut_right(clear_w).center(clear_w, 28.0);
    let can_clear = !st.editor.doc.items.is_empty() || st.editor.doc.crop.is_some();
    ui.p.fill(clear_r, 9.0, c.card);
    ui.center(clear_lbl, clear_r, 11.8, 600, if can_clear { c.text } else { c.faint });
    if can_clear {
        ui.spot(clear_r, clear_lbl, 9.0, Act::EditorClear);
    }
    si.cut_right(8.0);

    let redo_r = si.cut_right(30.0).center(28.0, 28.0);
    let can_redo = st.editor.doc.can_redo();
    ui.p.circle(redo_r.cx(), redo_r.cy(), 14.0, c.card);
    ui.p.icon(g::FORWARD, redo_r, 13.5, if can_redo { c.text } else { c.faint });
    if can_redo {
        ui.spot(redo_r, "Redo", 14.0, Act::EditorRedo).tip = Some("Redo (Ctrl+Y)".into());
    }
    si.cut_right(6.0);

    let undo_r = si.cut_right(30.0).center(28.0, 28.0);
    let can_undo = st.editor.doc.can_undo();
    ui.p.circle(undo_r.cx(), undo_r.cy(), 14.0, c.card);
    ui.p.icon(g::UNDO, undo_r, 14.0, if can_undo { c.text } else { c.faint });
    if can_undo {
        ui.spot(undo_r, tr("Undo"), 14.0, Act::EditorUndo).tip = Some("Undo (Ctrl+Z)".into());
    }
    si.cut_right(12.0);

    // Left: 6 crisp color swatches (`26px` hit circle, `9px` radius dot, sleek white active ring).
    for &(name, argb) in SWATCHES {
        let sr = si.cut_left(28.0).center(26.0, 26.0);
        let on = st.editor.color == argb;
        let col = argb_color(argb);
        if on {
            ui.p.stroke(rect(sr.cx() - 12.0, sr.cy() - 12.0, 24.0, 24.0), 12.0, 1.8, Color::WHITE);
        }
        ui.p.circle(sr.cx(), sr.cy(), 9.0, col);
        ui.p.stroke(rect(sr.cx() - 9.0, sr.cy() - 9.0, 18.0, 18.0), 9.0, 1.0, c.line.alpha(0.8));
        let s = ui.spot(sr, name, 13.0, Act::EditorColor(argb));
        s.role = Role::Toggle(on);
        s.tip = Some(name.into());
        si.cut_left(6.0);
    }

    si.cut_left(8.0);
    ui.p.fill(rect(si.x, si.y + 4.0, 1.0, si.h - 8.0), 0.0, c.line.alpha(0.75));
    si.cut_left(12.0);

    // Segmented S / M / L thickness pill.
    let seg_w = 104.0;
    let seg_r = si.cut_left(seg_w).center(seg_w, 28.0);
    ui.p.fill(seg_r, 10.0, c.card);
    ui.p.stroke(seg_r, 10.0, 1.0, c.line.alpha(0.65));
    let seg_cols = seg_r.inset(3.0, 3.0).columns(THICKNESSES.len(), 2.0);
    for (&(lbl, thick), cell) in THICKNESSES.iter().zip(seg_cols) {
        let on = (st.editor.thickness - thick).abs() < 0.75;
        if on {
            ui.p.fill(cell, 7.5, c.accent);
        }
        ui.center(lbl, cell, 11.6, 700, if on { c.on_accent } else { c.dim });
        let s = ui.spot(cell, lbl, 7.5, Act::EditorThickness(thick));
        s.role = Role::Toggle(on);
    }

    // Bottom status bar (reserved before computing centered canvas stage).
    let mut bot = a.cut_bottom(BOT_H);
    a.cut_bottom(GAP);

    // Center interactive canvas stage (`16px` rounded obsidian frame).
    ui.p.fill(a, 16.0, if c.dark { rgb(0x09090B) } else { c.well });
    ui.p.stroke(a, 16.0, 1.0, c.line.alpha(0.75));

    let (img_w, img_h) = st
        .editor
        .bitmap
        .as_ref()
        .map(|b| (b.w.max(1) as f32, b.h.max(1) as f32))
        .or_else(|| st.editor.pixels.as_ref().map(|p| (p.w.max(1) as f32, p.h.max(1) as f32)))
        .unwrap_or((1280.0, 720.0));
    let inner_a = a.inset(10.0, 10.0);
    let k = (inner_a.w / img_w).min(inner_a.h / img_h);
    let canvas_r = inner_a.center((img_w * k).max(16.0), (img_h * k).max(16.0));
    st.editor.canvas_rect.set(canvas_r);

    if let Some(ref bmp) = st.editor.bitmap {
        ui.p.image(bmp, canvas_r, 10.0, 1.0);
    } else {
        ui.center(tr("Screenshot"), canvas_r, 15.0, 600, c.dim);
    }

    // Draw committed annotations + active in-progress stroke/shape inside the canvas clip.
    ui.p.clip(canvas_r);
    for ann in &st.editor.doc.items {
        draw_annotation(ui, canvas_r, ann);
    }
    if let Some(ref active) = st.editor.active {
        draw_annotation(ui, canvas_r, active);
    }
    // Crop overlay (active drag or committed crop rectangle).
    let crop_rect = st.editor.crop_drag.map(|(p0, p1)| {
        let x0 = p0.0.min(p1.0).clamp(0.0, 1.0);
        let y0 = p0.1.min(p1.1).clamp(0.0, 1.0);
        let x1 = p0.0.max(p1.0).clamp(0.0, 1.0);
        let y1 = p0.1.max(p1.1).clamp(0.0, 1.0);
        (x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }).or(st.editor.doc.crop);
    if let Some((cx, cy, cw, ch)) = crop_rect {
        if cw > 0.01 && ch > 0.01 {
            let sel = rect(
                canvas_r.x + cx * canvas_r.w,
                canvas_r.y + cy * canvas_r.h,
                cw * canvas_r.w,
                ch * canvas_r.h,
            );
            let veil = Color::BLACK.alpha(0.52);
            ui.p.fill(rect(canvas_r.x, canvas_r.y, canvas_r.w, (sel.y - canvas_r.y).max(0.0)), 0.0, veil);
            ui.p.fill(rect(canvas_r.x, sel.bottom(), canvas_r.w, (canvas_r.bottom() - sel.bottom()).max(0.0)), 0.0, veil);
            ui.p.fill(rect(canvas_r.x, sel.y, (sel.x - canvas_r.x).max(0.0), sel.h), 0.0, veil);
            ui.p.fill(rect(sel.right(), sel.y, (canvas_r.right() - sel.right()).max(0.0), sel.h), 0.0, veil);
            ui.p.stroke(sel, 2.0, 1.8, Color::WHITE);
            for (hx, hy) in [
                (sel.x, sel.y),
                (sel.right(), sel.y),
                (sel.x, sel.bottom()),
                (sel.right(), sel.bottom()),
            ] {
                ui.p.circle(hx, hy, 4.2, Color::WHITE);
            }
        }
    }

    // Inline text entry box when placing a text annotation (`Field::EditorText`).
    if let Some((tx, ty)) = st.editor.text_at {
        let px = (canvas_r.x + tx * canvas_r.w).clamp(canvas_r.x + 8.0, (canvas_r.right() - 208.0).max(canvas_r.x + 8.0));
        let py = (canvas_r.y + ty * canvas_r.h).clamp(canvas_r.y + 8.0, (canvas_r.bottom() - 38.0).max(canvas_r.y + 8.0));
        let box_r = rect(px, py, 200.0_f32.min(canvas_r.w - 16.0), 32.0);
        ui.p.fill(box_r, 9.0, Color::BLACK.alpha(0.82));
        ui.p.stroke(box_r, 9.0, 1.3, argb_color(st.editor.color));
        ui.field(box_r, Field::EditorText, "Type label…", None, 13.5);
    }
    ui.p.unclip();

    // Bottom status bar: resolution chip + quality pill on left, saved confirmation or shortcuts on right.
    let res_s = format!("{} × {}", img_w as u32, img_h as u32);
    let q_s = quality_badge(st.cfg.capture.shot_quality);
    let res_w = (ui.p.measure(&res_s, 11.8, 700).ceil() + 20.0).clamp(72.0, 130.0);
    let res_p = bot.cut_left(res_w).center(res_w, 24.0);
    ui.p.fill(res_p, 12.0, c.card);
    ui.p.stroke(res_p, 12.0, 1.0, c.line.alpha(0.6));
    ui.center(&res_s, res_p, 11.8, 700, c.text);
    bot.cut_left(8.0);

    let qw = (ui.p.measure(q_s, 11.4, 600).ceil() + 20.0).clamp(80.0, 140.0);
    let qp = bot.cut_left(qw).center(qw, 24.0);
    ui.p.fill(qp, 12.0, c.well);
    ui.center(q_s, qp, 11.4, 600, c.dim);
    bot.cut_left(12.0);

    let now = std::time::Instant::now();
    if let Some((ref notice, until)) = st.editor.saved_notice {
        if until > now {
            let nw = (ui.p.measure(notice, 11.8, 700).ceil() + 28.0).min(bot.w);
            let nr = bot.cut_right(nw).center(nw, 24.0);
            ui.p.fill(nr, 12.0, c.good.alpha(if c.dark { 0.20 } else { 0.14 }));
            ui.center(notice, nr, 11.8, 700, c.good);
            return;
        }
    }
    let hints = "Ctrl+Z Undo · Ctrl+C Copy · Ctrl+S Save · Esc Close";
    ui.right(hints, bot, 11.4, 500, c.faint);
}

fn draw_toolbar_cta(ui: &mut Ui, r: Rect, glyph: char, label: &str, primary: bool, act: Act) {
    let c = ui.c;
    ui.p.fill(r, 11.0, if primary { c.accent } else { c.well });
    if !primary {
        ui.p.stroke(r, 11.0, 1.0, c.line.alpha(0.75));
    }
    let fg = if primary { c.on_accent } else { c.text };
    let mut inner = r.inset(11.0, 0.0);
    ui.p.icon(glyph, inner.cut_left(15.0), 14.5, fg);
    inner.cut_left(6.0);
    ui.text(label, inner, 12.5, 700, fg);
    ui.spot(r, label, 11.0, act).tip = Some(label.into());
}

fn draw_annotation(ui: &Ui, canvas: Rect, ann: &Annotation) {
    let map = |pt: (f32, f32)| -> (f32, f32) {
        (canvas.x + pt.0 * canvas.w, canvas.y + pt.1 * canvas.h)
    };
    let col = argb_color(ann.color);
    let w = ann.thickness.clamp(1.2, 24.0);

    match &ann.kind {
        AnnotationKind::Pen(pts) => {
            if pts.len() >= 2 {
                let mapped: Vec<(f32, f32)> = pts.iter().copied().map(map).collect();
                ui.p.polyline(&mapped, w, col, false);
            } else if let Some(&p) = pts.first() {
                let (x, y) = map(p);
                ui.p.circle(x, y, w * 0.5, col);
            }
        }
        AnnotationKind::Highlighter(pts) => {
            let hl = col.alpha(0.38);
            let hw = (w * 3.2).clamp(8.0, 32.0);
            if pts.len() >= 2 {
                let mapped: Vec<(f32, f32)> = pts.iter().copied().map(map).collect();
                ui.p.polyline(&mapped, hw, hl, false);
            } else if let Some(&p) = pts.first() {
                let (x, y) = map(p);
                ui.p.circle(x, y, hw * 0.5, hl);
            }
        }
        AnnotationKind::Arrow { from, to } => {
            let a = map(*from);
            let b = map(*to);
            ui.p.line(a, b, w, col);
            let dx = b.0 - a.0;
            let dy = b.1 - a.1;
            let len = dx.hypot(dy);
            if len > 4.0 {
                let ux = dx / len;
                let uy = dy / len;
                let head = (w * 3.8).clamp(11.0, 26.0);
                let wing = head * 0.58;
                let bx = b.0 - ux * head;
                let by = b.1 - uy * head;
                let p1 = (bx - uy * wing, by + ux * wing);
                let p2 = (bx + uy * wing, by - ux * wing);
                ui.p.line(b, p1, w, col);
                ui.p.line(b, p2, w, col);
            }
        }
        AnnotationKind::Rect { a, b } => {
            let p0 = map(*a);
            let p1 = map(*b);
            let r = rect(p0.0.min(p1.0), p0.1.min(p1.1), (p1.0 - p0.0).abs().max(2.0), (p1.1 - p0.1).abs().max(2.0));
            ui.p.stroke(r, 4.0, w, col);
        }
        AnnotationKind::Blur { a, b } => {
            let p0 = map(*a);
            let p1 = map(*b);
            let r = rect(p0.0.min(p1.0), p0.1.min(p1.1), (p1.0 - p0.0).abs().max(4.0), (p1.1 - p0.1).abs().max(4.0));
            ui.p.fill(r, 4.0, rgb(0x16161B).alpha(0.86));
            let cell = 8.0;
            let cols = (r.w / cell).ceil() as usize;
            let rows = (r.h / cell).ceil() as usize;
            for gy in 0..rows.min(64) {
                for gx in 0..cols.min(96) {
                    if (gx + gy) % 2 == 0 {
                        let cx = r.x + gx as f32 * cell;
                        let cy = r.y + gy as f32 * cell;
                        let cw = (r.right() - cx).min(cell);
                        let ch = (r.bottom() - cy).min(cell);
                        ui.p.fill(rect(cx, cy, cw, ch), 0.0, Color::WHITE.alpha(0.11));
                    }
                }
            }
            ui.p.stroke(r, 4.0, 1.0, Color::WHITE.alpha(0.32));
        }
        AnnotationKind::Text { at, text } => {
            if text.trim().is_empty() {
                return;
            }
            let (x, y) = map(*at);
            let font_sz = (12.0 + w * 1.8).clamp(13.0, 28.0);
            let tw = (ui.p.measure(text, font_sz, 700).ceil() + 14.0).min((canvas.right() - x).max(40.0));
            let th = font_sz + 10.0;
            let tr_r = rect(x, y, tw, th);
            ui.p.fill(tr_r, 6.0, Color::BLACK.alpha(0.55));
            ui.p.text(
                text,
                tr_r.inset(6.0, 3.0),
                TextStyle { size: font_sz, weight: 700, align: Align::Left, color: col, wrap: false },
            );
        }
    }
}
