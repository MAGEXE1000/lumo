//! Built-in Smooth Calculator (`What::Calc`), 8-category Unit Converter (`What::Convert`),
//! and safe Disk Space Cleanup (`What::Disk`) panels.
use crate::state::*;
use crate::ui::*;
use smooth_core::convert::{format_num, Category};
use smooth_core::i18n::tr;
use smooth_core::rect;
use smooth_platform::disk::CleanupKind;

const PAD: f32 = 16.0;

// ---------------------------------------------------------------------------
// Calculator (`What::Calc`)
// ---------------------------------------------------------------------------

pub fn calc_size(ctx: Ctx) -> (f32, f32) {
    (360.0, 444.0f32.min(ctx.h - 24.0))
}

pub fn draw_calc(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);

    ui.out.entrance = Some(Entrance::card(0));
    let mut head = a.cut_top(36.0);
    a.cut_top(10.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Tools));
    head.cut_left(10.0);

    let copy_r = head.cut_right(34.0).center(34.0, 34.0);
    ui.p.circle(copy_r.cx(), copy_r.cy(), 17.0, c.card);
    ui.p.icon(g::COPY, copy_r, 16.0, c.text);
    ui.spot(copy_r, tr("Copy"), 17.0, Act::CalcCopy).tip = Some(tr("Copy").into());
    head.cut_right(8.0);
    ui.enter_heading("calc:hdr:title", tr("Calculator"), head, 18.5, 700, c.text, smooth_compose::Align::Left);

    // Display card (click to copy).
    let disp = a.cut_top(84.0);
    a.cut_top(12.0);
    ui.card(disp);
    ui.spot(disp, tr("Copy"), c.card_radius, Act::CalcCopy).tip = Some(tr("Copy").into());
    let inner = disp.inset(16.0, 10.0);
    let expr_shown = if st.calc_expr.is_empty() { "0" } else { &st.calc_expr };
    if st.calc_result.is_empty() {
        ui.right(expr_shown, inner, 30.0, 700, c.text);
    } else {
        ui.right(expr_shown, rect(inner.x, inner.y + 4.0, inner.w, 20.0), 14.0, 500, c.dim);
        ui.right(&st.calc_result, rect(inner.x, inner.y + 26.0, inner.w, 36.0), 28.0, 800, c.good);
    }

    // 5×4 crisp rounded keypad.
    let keys: [[(&str, &str, u8); 4]; 5] = [
        [("C", "C", 1), ("( )", "()", 1), ("%", "%", 1), ("÷", "÷", 2)],
        [("7", "7", 0), ("8", "8", 0), ("9", "9", 0), ("×", "×", 2)],
        [("4", "4", 0), ("5", "5", 0), ("6", "6", 0), ("−", "-", 2)],
        [("1", "1", 0), ("2", "2", 0), ("3", "3", 0), ("+", "+", 2)],
        [("±", "+/-", 1), ("0", "0", 0), (".", ".", 0), ("=", "=", 3)],
    ];
    let gap = 8.0;
    let row_h = ((a.h - gap * 4.0) / 5.0).max(44.0);
    for (ri, line) in keys.iter().enumerate() {
        let r = a.cut_top(row_h);
        if ri < 4 {
            a.cut_top(gap);
        }
        for (cell, (label, tok, kind)) in r.columns(4, gap).into_iter().zip(line.iter()) {
            let (bg, fg) = match kind {
                3 => (c.accent, c.on_accent),
                2 => (c.warn, ink_on(c.warn)),
                1 => (c.raised, c.text),
                _ => (c.card, c.text),
            };
            let rad = 14.0;
            ui.p.fill(cell, rad, bg);
            ui.center(label, cell, 17.5, 700, fg);
            ui.spot(cell, label, rad, Act::CalcKey((*tok).into()));
        }
    }
}

// ---------------------------------------------------------------------------
// 8-Category Unit Converter (`What::Convert`)
// ---------------------------------------------------------------------------

pub fn convert_size(ctx: Ctx) -> (f32, f32) {
    (416.0, 488.0f32.min(ctx.h - 24.0))
}

pub fn category_label(cat: Category) -> &'static str {
    match cat {
        Category::Length => tr("Length"),
        Category::Weight => tr("Weight"),
        Category::Temp => tr("Temperature"),
        Category::Data => tr("Data"),
        Category::Speed => tr("Speed"),
        Category::Time => tr("Time"),
        Category::Area => tr("Area"),
        Category::Volume => tr("Volume"),
    }
}

pub fn draw_convert(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);

    ui.out.entrance = Some(Entrance::card(0));
    let mut head = a.cut_top(36.0);
    a.cut_top(10.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Tools));
    head.cut_left(10.0);

    let swap_r = head.cut_right(34.0).center(34.0, 34.0);
    ui.p.circle(swap_r.cx(), swap_r.cy(), 17.0, c.card);
    ui.p.icon(g::CONVERT, swap_r, 17.0, c.text);
    ui.spot(swap_r, tr("Swap units"), 17.0, Act::ConvertSwap).tip = Some(tr("Swap units").into());
    head.cut_right(8.0);
    ui.enter_heading("conv:hdr:title", tr("Convert"), head, 18.5, 700, c.text, smooth_compose::Align::Left);

    // 4×2 category pills (all 8 categories visible cleanly without truncation).
    for (ri, chunk) in Category::ALL.chunks(4).enumerate() {
        let row = a.cut_top(32.0);
        for (&cat, cell) in chunk.iter().zip(row.columns(4, 6.0)) {
            let on = st.convert_cat == cat;
            ui.p.fill(cell, 11.0, if on { c.accent } else { c.card });
            ui.center(category_label(cat), cell.inset(3.0, 0.0), 11.8, 700, if on { c.on_accent } else { c.dim });
            ui.spot(cell, category_label(cat), 11.0, Act::ConvertCat(cat)).role = Role::Radio(on);
        }
        if ri == 0 {
            a.cut_top(6.0);
        }
    }
    a.cut_top(12.0);

    // Input value + Swap + Live result hero card.
    let val_card = a.cut_top(126.0);
    a.cut_top(12.0);
    ui.card(val_card);
    let mut vc = val_card.inset(14.0, 12.0);
    let mut in_row = vc.cut_top(40.0);
    let from_sym = st.convert_from.symbol();
    let fsw = (ui.p.measure(from_sym, 13.5, 700) + 22.0).max(48.0);
    let fs_pill = in_row.cut_right(fsw).center(fsw, 34.0);
    ui.p.fill(fs_pill, 11.0, c.track);
    ui.center(from_sym, fs_pill, 13.5, 700, c.text);
    in_row.cut_right(8.0);
    ui.field(in_row, Field::Convert, "1", None, 16.0);

    vc.cut_top(10.0);
    let raw = st.draft(Field::Convert).trim();
    let input_num = if raw.is_empty() {
        1.0
    } else {
        raw.replace(',', ".").parse::<f64>().unwrap_or(1.0)
    };
    let converted = st.convert_from.convert(input_num, st.convert_to);
    let mut out_row = vc.cut_top(48.0);
    let copy_btn = out_row.cut_right(36.0).center(34.0, 34.0);
    ui.p.circle(copy_btn.cx(), copy_btn.cy(), 17.0, c.track);
    ui.p.icon(g::COPY, copy_btn, 16.0, c.text);
    ui.spot(copy_btn, tr("Copy"), 17.0, Act::ConvertCopy).tip = Some(tr("Copy").into());
    out_row.cut_right(8.0);
    let out_txt = match converted {
        Some(v) => format!("{} {}", format_num(v), st.convert_to.symbol()),
        None => "—".to_string(),
    };
    ui.text(&out_txt, out_row, 24.0, 800, c.good);
    ui.spot(out_row, tr("Copy"), 10.0, Act::ConvertCopy).glow = None;

    // From / To unit pickers side-by-side.
    let units = st.convert_cat.units();
    let cols = a.columns(2, 10.0);
    for (is_from, mut col) in [(true, cols[0]), (false, cols[1])] {
        let heading = if is_from { tr("From") } else { tr("To") };
        ui.text(heading, col.cut_top(22.0).inset(4.0, 0.0), 12.0, 700, c.dim);
        col.cut_top(4.0);
        let active = if is_from { st.convert_from } else { st.convert_to };
        let grid_cols = if units.len() <= 4 { 2 } else { 3 };
        let rows = units.len().div_ceil(grid_cols).max(1);
        let rh = ((col.h - (rows.saturating_sub(1) as f32) * 6.0) / rows as f32).clamp(32.0, 44.0);
        for chunk in units.chunks(grid_cols) {
            let r = col.cut_top(rh);
            for (&u, cell) in chunk.iter().zip(r.columns(grid_cols, 6.0)) {
                let on = u == active;
                ui.p.fill(cell, 11.0, if on { c.accent } else { c.card });
                ui.center(u.symbol(), cell.inset(2.0, 0.0), 12.2, 700, if on { c.on_accent } else { c.text });
                ui.spot(cell, u.symbol(), 11.0, Act::ConvertUnit { from: is_from, unit: u }).role = Role::Radio(on);
            }
            col.cut_top(6.0);
        }
    }
}

// ---------------------------------------------------------------------------
// Safe Disk Space Cleanup (`What::Disk`)
// ---------------------------------------------------------------------------

const CAT_ROW_H: f32 = 56.0;

fn cleanup_label(kind: CleanupKind) -> &'static str {
    match kind {
        CleanupKind::RecycleBin => tr("Recycle Bin"),
        CleanupKind::UserTemp => tr("Temporary files"),
        CleanupKind::WindowsTemp => tr("Windows temp"),
        CleanupKind::BrowserCaches => tr("Browser caches"),
        CleanupKind::ShaderCache => tr("Shader caches"),
        CleanupKind::ThumbnailCache => tr("Thumbnail cache"),
    }
}

pub fn disk_size(st: &State, ctx: Ctx) -> (f32, f32) {
    let report_h = if st.disk_report.is_some() { 48.0 } else { 0.0 };
    let h = PAD + 36.0 + 10.0 + 96.0 + 12.0 + 24.0 + (CleanupKind::ALL.len() as f32 * CAT_ROW_H).min(276.0) + 12.0 + report_h + 44.0 + PAD;
    (402.0, h.min(ctx.h - 24.0))
}

pub fn draw_disk(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);

    // Header: < Storage + Refresh.
    let mut head = a.cut_top(36.0);
    a.cut_top(10.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Home));
    head.cut_left(10.0);

    let ref_r = head.cut_right(34.0).center(34.0, 34.0);
    ui.p.circle(ref_r.cx(), ref_r.cy(), 17.0, c.card);
    ui.p.icon(g::REFRESH, ref_r, 16.5, if st.disk_loading { c.accent } else { c.text });
    ui.spot(ref_r, tr("Refresh"), 17.0, Act::DiskRefresh).tip = Some(tr("Refresh").into());
    head.cut_right(8.0);
    ui.enter_heading("disk:hdr:title", tr("Disk cleanup"), head, 18.5, 700, c.text, smooth_compose::Align::Left);

    // Hero storage summary card.
    let hero = a.cut_top(96.0);
    a.cut_top(12.0);
    ui.card(hero);
    let mut hr = hero.inset(16.0, 12.0);
    let (total, used, free, reclaim) = match &st.disk_summary {
        Some(s) => (s.total_bytes, s.used_bytes, s.free_bytes, s.reclaimable_bytes),
        None => {
            let d = st.stats.disks.first().cloned().unwrap_or_default();
            (d.total, d.total.saturating_sub(d.free), d.free, 0)
        }
    };
    let used_frac = if total > 0 { (used as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
    let mut top = hr.cut_top(44.0);
    let ring = top.cut_left(44.0);
    ui.p.ring(ring.cx(), ring.cy(), 18.0, 4.5, used_frac, super::bar::load_color(&c, used_frac), c.track);
    ui.p.icon(g::DISK, ring, 16.0, c.text);
    top.cut_left(12.0);
    if reclaim > 0 {
        let rec_txt = tr("{} reclaimable").replace("{}", &bytes(reclaim));
        let rw = ui.p.measure(&rec_txt, 12.0, 700) + 18.0;
        let pill = top.cut_right(rw).center(rw, 26.0);
        ui.p.fill(pill, 13.0, c.good.alpha(0.18));
        ui.center(&rec_txt, pill, 12.0, 700, c.good);
        top.cut_right(6.0);
    }
    let free_title = tr("{} free").replace("{}", &bytes(free));
    ui.text(&free_title, rect(top.x, top.y + 2.0, top.w, 22.0), 17.5, 800, c.text);
    let sub = format!("{} / {}", bytes(used), bytes(total));
    ui.text(&sub, rect(top.x, top.y + 24.0, top.w, 17.0), 12.0, 500, c.dim);

    hr.cut_top(8.0);
    let bar = rect(hr.x, hr.y, hr.w, 16.0);
    let busy = st.disk_loading || st.disk_cleaning;
    ui.wavy_progress(
        "disk:hero:bar",
        bar,
        if busy { -1.0 } else { used_frac },
        super::bar::load_color(&c, used_frac),
        c.track,
        busy,
    );

    // Bottom clean button + optional last cleanup report banner.
    let mut foot = a.cut_bottom(44.0);
    a.cut_bottom(10.0);
    if let Some(rep) = &st.disk_report {
        let banner = a.cut_bottom(38.0);
        a.cut_bottom(10.0);
        ui.p.fill(banner, 12.0, c.good.alpha(0.16));
        let msg = tr("Freed {} ({} files)").replace("{}", &bytes(rep.freed_bytes));
        let msg = msg.replacen("{}", &rep.files_removed.to_string(), 1);
        ui.center(&msg, banner.inset(10.0, 0.0), 12.5, 700, c.good);
    }
    let selected_bytes: u64 = st
        .disk_summary
        .as_ref()
        .map(|s| s.categories.iter().filter(|cat| st.disk_selected.contains(&cat.kind)).map(|cat| cat.bytes).sum())
        .unwrap_or(0);
    let clean_lbl = if st.disk_cleaning {
        tr("Cleaning…").to_string()
    } else if selected_bytes > 0 {
        tr("Clean selected ({})").replace("{}", &bytes(selected_bytes))
    } else {
        tr("Clean selected").to_string()
    };
    let can_clean = !st.disk_cleaning && !st.disk_selected.is_empty();
    let settings_w = 44.0;
    let set_btn = foot.cut_right(settings_w);
    foot.cut_right(8.0);
    ui.p.fill(set_btn, 14.0, c.card);
    ui.p.icon(g::EXTERNAL, set_btn, 18.0, c.text);
    ui.spot(set_btn, tr("Free up space"), 14.0, Act::Url("ms-settings:storagesense".into())).tip = Some(tr("Free up space").into());

    ui.p.fill(foot, 14.0, if can_clean { c.accent } else { c.track });
    let mut btn_in = foot.center((ui.p.measure(&clean_lbl, 13.5, 700) + 26.0).min(foot.w - 16.0), foot.h);
    let fg = if can_clean { c.on_accent } else { c.dim };
    ui.p.icon(g::TRASH_FULL, btn_in.cut_left(18.0), 16.5, fg);
    btn_in.cut_left(6.0);
    ui.text(&clean_lbl, btn_in, 13.5, 700, fg);
    if can_clean {
        ui.spot(foot, &clean_lbl, 14.0, Act::DiskClean);
    }

    // Category checklist header + scrollable body.
    ui.text(tr("Safe to clean"), a.cut_top(24.0).inset(4.0, 0.0), 12.5, 700, c.dim);
    if st.disk_loading && st.disk_summary.is_none() {
        ui.empty(a, g::DISK, tr("Scanning caches…"), "");
    } else {
        ui.out.body = Some((a, CleanupKind::ALL.len() as f32 * CAT_ROW_H + 4.0));
    }
}

pub fn disk_body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    for kind in CleanupKind::ALL {
        let row = a.cut_top(CAT_ROW_H).inset(0.0, 3.0);
        let on = st.disk_selected.contains(&kind);
        let (sz, count) = st
            .disk_summary
            .as_ref()
            .and_then(|s| s.categories.iter().find(|x| x.kind == kind))
            .map_or((0, 0), |x| (x.bytes, x.file_count));
        ui.card(row);
        ui.spot(row, cleanup_label(kind), c.card_radius, Act::DiskToggle(kind)).role = Role::Toggle(on);

        let mut r = row.inset(12.0, 0.0);
        let chk = r.cut_left(24.0).center(20.0, 20.0);
        ui.out.sprites.push(Sprite {
            key: format!("disk:chk:{kind:?}"),
            r: chk,
            draw: Drawn::CheckDot { checked: on, bg: if on { c.accent } else { c.faint }, fg: c.on_accent },
            magnify: false,
            delay_ms: 0,
        });
        r.cut_left(10.0);
        let size_txt = if sz == 0 { "0 B".to_string() } else { bytes(sz) };
        let sw = ui.p.measure(&size_txt, 13.0, 700) + 6.0;
        ui.right(&size_txt, r.cut_right(sw), 13.0, 700, if sz > 0 { c.text } else { c.faint });
        r.cut_right(8.0);
        ui.text(cleanup_label(kind), rect(r.x, r.y + 7.0, r.w, 19.0), 13.5, 700, c.text);
        let sub = if count == 0 {
            tr("Empty").to_string()
        } else {
            smooth_core::i18n::plural(count, "item", "items")
        };
        ui.text(&sub, rect(r.x, r.y + 26.0, r.w, 16.0), 11.5, 500, c.dim);
    }
}
