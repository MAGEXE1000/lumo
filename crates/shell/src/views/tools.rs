//! Built-in Smooth Calculator (`What::Calc`), 8-category Unit Converter (`What::Convert`),
//! and safe Disk Space Cleanup (`What::Disk`) panels.
use crate::state::*;
use crate::ui::*;
use lumo_core::convert::{format_num, Category};
use lumo_core::i18n::tr;
use lumo_core::rect;
use lumo_platform::disk::CleanupKind;

const PAD: f32 = 16.0;

// ---------------------------------------------------------------------------
// Calculator (`What::Calc`)
// ---------------------------------------------------------------------------

pub fn calc_size(st: &State, ctx: Ctx) -> (f32, f32) {
    match st.calc_mode {
        CalcMode::Calc => (386.0_f32.min(ctx.w - 24.0), 488.0_f32.min(ctx.h - 24.0)),
        CalcMode::Convert => (416.0_f32.min(ctx.w - 24.0), 530.0_f32.min(ctx.h - 24.0)),
    }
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

    if st.calc_mode == CalcMode::Convert {
        let swap_r = head.cut_right(34.0).center(34.0, 34.0);
        ui.p.circle(swap_r.cx(), swap_r.cy(), 17.0, c.card);
        ui.p.icon(g::CONVERT, swap_r, 17.0, c.text);
        ui.spot(swap_r, tr("Swap units"), 17.0, Act::ConvertSwap).tip = Some(tr("Swap units").into());
        head.cut_right(8.0);
    } else {
        let copy_r = head.cut_right(34.0).center(34.0, 34.0);
        ui.p.circle(copy_r.cx(), copy_r.cy(), 17.0, c.card);
        ui.p.icon(g::COPY, copy_r, 16.0, c.text);
        ui.spot(copy_r, tr("Copy"), 17.0, Act::CalcCopy).tip = Some(tr("Copy").into());
        head.cut_right(8.0);
    }

    let heading = if st.calc_mode == CalcMode::Convert { tr("Convert") } else { tr("Calculator") };
    ui.enter_heading("calc:hdr:title", heading, head, 18.0, 700, c.text, lumo_compose::Align::Left);

    // GPU-sliding `Calculator | Convert` segmented tab bar.
    let mode_tabs = [
        (tr("Calculator").to_string(), st.calc_mode == CalcMode::Calc, Act::CalcSetMode(CalcMode::Calc)),
        (tr("Convert").to_string(), st.calc_mode == CalcMode::Convert, Act::CalcSetMode(CalcMode::Convert)),
    ];
    ui.segments(a.cut_top(34.0), &mode_tabs);
    a.cut_top(10.0);

    if st.calc_mode == CalcMode::Convert {
        draw_convert_body(ui, a);
        return;
    }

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
// 8-Category Unit Converter (`What::Convert` & `What::Calc` Convert tab)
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
    let c = ui.c;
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
    ui.enter_heading("conv:hdr:title", tr("Convert"), head, 18.5, 700, c.text, lumo_compose::Align::Left);

    draw_convert_body(ui, a);
}

fn draw_convert_body(ui: &mut Ui, mut a: lumo_core::Rect) {
    let (st, c) = (ui.st, ui.c);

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
        CleanupKind::CrashDumps => tr("Crash dumps"),
        CleanupKind::DeliveryOpt => tr("Delivery optimization"),
        CleanupKind::WindowsUpdate => tr("Windows Update cache"),
        CleanupKind::AppCaches => tr("App caches"),
        CleanupKind::DevCaches => tr("Dev package caches"),
        CleanupKind::WindowsLogs => tr("Windows logs"),
        CleanupKind::OldInstallers => tr("Old installers (30d+)"),
    }
}

fn visible_disk_targets(st: &State) -> Vec<&lumo_platform::disk::CleanupTarget> {
    let want_deep = st.disk_mode == DiskMode::Deep;
    st.disk_targets.iter().filter(|t| t.deep == want_deep).collect()
}

fn visible_disk_kinds(st: &State) -> Vec<CleanupKind> {
    let want_deep = st.disk_mode == DiskMode::Deep;
    CleanupKind::ALL.into_iter().filter(|k| k.is_deep() == want_deep).collect()
}

fn division_label(k: lumo_platform::disk::StorageCategoryKind) -> &'static str {
    use lumo_platform::disk::StorageCategoryKind as K;
    match k {
        K::Apps => tr("Apps"),
        K::System => tr("System"),
        K::MediaGames => tr("Media"),
        K::DownloadsDocs => tr("Docs"),
        K::CachesTemp => tr("Caches"),
        K::RecycleBin => tr("Trash"),
        K::Other => tr("Other"),
        K::Free => tr("Free"),
    }
}

fn usb_section_height(st: &State) -> f32 {
    if st.usb_drives.is_empty() && st.usb_locked.is_none() {
        return 0.0;
    }
    let rows_h = st.usb_drives.len().min(3) as f32 * 48.0;
    let lock_h = if st.usb_locked.is_some() { 42.0 } else { 0.0 };
    22.0 + rows_h + lock_h + 10.0
}

pub fn disk_size(st: &State, ctx: Ctx) -> (f32, f32) {
    let report_h = if st.disk_clean_result.is_some() || st.disk_report.is_some() { 46.0 } else { 0.0 };
    let usb_h = usb_section_height(st);
    let n = if !st.disk_targets.is_empty() {
        visible_disk_targets(st).len()
    } else {
        visible_disk_kinds(st).len()
    }
    .max(5);
    let list_h = (n as f32 * CAT_ROW_H).min(248.0);
    let h = PAD + 36.0 + 10.0 + 148.0 + 10.0 + usb_h + 34.0 + 8.0 + 26.0 + list_h + 12.0 + report_h + 44.0 + PAD;
    (442.0_f32.min(ctx.w - 24.0), h.min(ctx.h - 28.0))
}

pub fn draw_disk(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    // Header: `<` Back + bold "Storage" + used/total readout + Rescan icon button.
    let mut head = a.cut_top(36.0);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    let back_act = if st.can_go_back() { Act::PanelBack } else { Act::Open(What::Home) };
    ui.spot(back, tr("Back"), 17.0, back_act).tip = Some(tr("Back").into());
    head.cut_left(10.0);

    let ref_r = head.cut_right(34.0).center(34.0, 34.0);
    ui.p.circle(ref_r.cx(), ref_r.cy(), 17.0, c.card);
    ui.p.icon(g::REFRESH, ref_r, 16.0, if st.disk_loading { c.accent } else { c.text });
    ui.spot(ref_r, tr("Rescan"), 17.0, Act::DiskRescan).tip = Some(tr("Rescan").into());
    head.cut_right(8.0);

    let (total, used, free) = if let Some(b) = &st.disk_breakdown {
        (b.total_bytes, b.used_bytes, b.free_bytes)
    } else if let Some(s) = &st.disk_summary {
        (s.total_bytes, s.used_bytes, s.free_bytes)
    } else {
        let d = st.stats.disks.first().cloned().unwrap_or_default();
        (d.total, d.total.saturating_sub(d.free), d.free)
    };
    let summary_txt = format!("{} / {}", bytes(used), bytes(total));
    let sw = ui.p.measure(&summary_txt, 12.0, 600).ceil() + 8.0;
    ui.right(&summary_txt, head.cut_right(sw), 12.0, 600, c.dim);
    head.cut_right(6.0);
    ui.enter_heading("disk:hdr:title", tr("Storage"), head, 18.0, 800, c.text, lumo_compose::Align::Left);

    // Hero Glowing Dot-Matrix Storage Division Card!
    let hero = a.cut_top(148.0);
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);
    ui.card(hero);
    let mut hr = hero.inset(14.0, 12.0);

    let mut top = hr.cut_top(26.0);
    let free_lbl = tr("{} free").replace("{}", &bytes(free));
    let fw = ui.p.measure(&free_lbl, 13.5, 800).ceil() + 8.0;
    ui.text(&free_lbl, top.cut_left(fw.min(top.w * 0.6)), 13.5, 800, c.text);
    let drive_lbl = st.disk_breakdown.as_ref().map_or("C:\\", |b| b.drive_label.as_str());
    let pct_used = if total > 0 { ((used as f32 / total as f32) * 100.0).round() as u32 } else { 0 };
    let used_lbl = format!("{drive_lbl} · {pct_used}%");
    ui.right(&used_lbl, top, 12.0, 600, c.dim);
    hr.cut_top(6.0);

    // Animated Glowing Dot-Matrix Division Bar (`draw_storage_dot_matrix`).
    let bar_r = hr.cut_top(48.0);
    let segments: Vec<MatrixSegment> = if let Some(b) = &st.disk_breakdown {
        let denom = b.total_bytes.max(1) as f32;
        b.divisions
            .iter()
            .filter(|d| d.kind != lumo_platform::disk::StorageCategoryKind::Free && d.bytes > 0)
            .map(|d| MatrixSegment {
                frac: (d.bytes as f32 / denom).clamp(0.0, 1.0),
                color: lumo_core::color::rgb(d.color_hex),
            })
            .collect()
    } else {
        let frac = if total > 0 { (used as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
        vec![MatrixSegment { frac, color: c.accent }]
    };
    draw_storage_dot_matrix(ui.p, bar_r, &segments, st.disk_reveal_value(), c.dark);
    hr.cut_top(8.0);

    // Compact 2-row wrapping proportional legend (colored dot + concise label + exact size, zero truncation!).
    if let Some(b) = &st.disk_breakdown {
        let divs: Vec<_> = b.divisions.iter().filter(|d| d.bytes > 0).take(6).collect();
        let row1 = hr.cut_top(18.0);
        hr.cut_top(4.0);
        let row2 = hr.cut_top(18.0);
        for (slice, row_r) in [(&divs[..divs.len().min(3)], row1), (&divs[divs.len().min(3)..], row2)] {
            if slice.is_empty() {
                continue;
            }
            for (d, cell) in slice.iter().zip(row_r.columns(3, 6.0)) {
                let col = if d.kind == lumo_platform::disk::StorageCategoryKind::Free {
                    c.faint
                } else {
                    lumo_core::color::rgb(d.color_hex)
                };
                ui.p.circle(cell.x + 4.0, cell.cy(), 3.2, col);
                let sz = bytes(d.bytes);
                let lbl = format!("{} · {}", division_label(d.kind), sz);
                let fitted = super::ai::fit_line(ui, &lbl, cell.w - 11.0, 10.6, 600);
                ui.text(&fitted, rect(cell.x + 11.0, cell.y, cell.w - 11.0, cell.h), 10.6, 600, c.dim);
            }
        }
    }

    // Bottom CTA / Cleaning WavyBar + optional freed-bytes celebration banner.
    let foot = a.cut_bottom(44.0);
    ui.section_break(a.bottom() - 5.0);
    a.cut_bottom(10.0);
    if let Some(rep) = st.disk_clean_result.as_ref().or(st.disk_report.as_ref()) {
        let banner = a.cut_bottom(36.0);
        a.cut_bottom(10.0);
        ui.p.fill(banner, 12.0, c.good.alpha(if c.dark { 0.18 } else { 0.12 }));
        let mut bi = banner.inset(12.0, 0.0);
        ui.p.icon(g::CHECK, bi.cut_left(16.0), 14.0, c.good);
        bi.cut_left(6.0);
        let msg = tr("Freed {} ({} files)")
            .replace("{}", &bytes(rep.freed_bytes))
            .replacen("{}", &rep.files_removed.to_string(), 1);
        ui.text(&super::ai::fit_line(ui, &msg, bi.w, 12.2, 700), bi, 12.2, 700, c.good);
    }

    if st.disk_cleaning {
        ui.card(foot);
        let mut ci = foot.inset(12.0, 6.0);
        let lbl = if st.disk_clean_label.is_empty() { tr("Cleaning…") } else { st.disk_clean_label.as_str() };
        let pct_s = format!("{}%", (st.disk_clean_progress.clamp(0.0, 1.0) * 100.0).round() as u32);
        let top_c = ci.cut_top(15.0);
        ui.text(&super::ai::fit_line(ui, lbl, top_c.w - 42.0, 11.2, 700), rect(top_c.x, top_c.y, top_c.w - 42.0, top_c.h), 11.2, 700, c.text);
        ui.right(&pct_s, top_c, 11.2, 700, c.accent);
        ci.cut_top(3.0);
        let prog = if st.disk_clean_progress > 0.01 { st.disk_clean_progress } else { -1.0 };
        ui.wavy_progress("disk:clean:wave", ci, prog, c.accent, c.track, true);
    } else {
        let mut frow = foot;
        let selected_bytes: u64 = if !st.disk_targets.is_empty() {
            st.disk_targets
                .iter()
                .filter(|t| st.disk_target_selected.contains(&t.id))
                .map(|t| t.bytes)
                .sum()
        } else {
            st.disk_summary
                .as_ref()
                .map(|s| s.categories.iter().filter(|cat| st.disk_selected.contains(&cat.kind)).map(|cat| cat.bytes).sum())
                .unwrap_or(0)
        };
        let clean_lbl = if selected_bytes > 0 {
            format!("{} {}", tr("Clean"), bytes(selected_bytes))
        } else {
            tr("Clean selected").to_string()
        };
        let has_sel = !st.disk_target_selected.is_empty() || !st.disk_selected.is_empty();
        let set_btn = frow.cut_right(44.0);
        frow.cut_right(8.0);
        ui.p.fill(set_btn, 14.0, c.card);
        ui.p.icon(g::EXTERNAL, set_btn, 17.5, c.text);
        ui.spot(set_btn, tr("Free up space"), 14.0, Act::Url("ms-settings:storagesense".into()))
            .tip = Some(tr("Free up space").into());

        ui.p.fill(frow, 14.0, if has_sel { c.accent } else { c.track });
        let fg = if has_sel { c.on_accent } else { c.dim };
        let tw = ui.p.measure(&clean_lbl, 13.5, 700).ceil() + 28.0;
        let mut btn_in = frow.center(tw.min(frow.w - 16.0), frow.h);
        ui.p.icon(g::TRASH_FULL, btn_in.cut_left(18.0), 16.0, fg);
        btn_in.cut_left(6.0);
        ui.text(&clean_lbl, btn_in, 13.5, 700, fg);
        if has_sel {
            ui.spot(frow, &clean_lbl, 14.0, Act::DiskCleanSelected);
        }
    }

    // Removable USB drives safe-eject section + lock inspector when present.
    if !st.usb_drives.is_empty() || st.usb_locked.is_some() {
        ui.text(tr("Removable drives"), a.cut_top(20.0).inset(4.0, 0.0), 12.0, 700, c.dim);
        a.cut_top(2.0);
        for drv in st.usb_drives.iter().take(3) {
            let row = a.cut_top(46.0).inset(0.0, 2.0);
            ui.card(row);
            let mut r = row.inset(12.0, 0.0);
            let ejecting = st.usb_ejecting == Some(drv.letter);
            let elbl = if ejecting { tr("Ejecting…") } else { tr("Eject") };
            let ew = (ui.p.measure(elbl, 11.4, 700).ceil() + 40.0).max(76.0);
            let eb = r.cut_right(ew).center(ew, 26.0);
            ui.p.fill(eb, 13.0, c.raised);
            ui.p.stroke(eb, 13.0, 1.0, c.line);
            let mut ei = eb.inset(8.0, 0.0);
            ui.p.icon(g::EJECT, ei.cut_left(13.0), 12.0, if ejecting { c.accent } else { c.text });
            ei.cut_left(4.0);
            ui.text(elbl, ei, 11.4, 700, if ejecting { c.accent } else { c.text });
            if !ejecting {
                ui.spot(eb, elbl, 13.0, Act::UsbEject(drv.letter));
            }
            r.cut_right(8.0);

            ui.p.icon(g::USB_DRIVE, r.cut_left(20.0), 16.5, c.accent);
            r.cut_left(9.0);
            let title = if drv.label.is_empty() {
                format!("{} ({}:)", tr("USB Drive"), drv.letter)
            } else {
                format!("{} ({}:)", drv.label, drv.letter)
            };
            let cap = if drv.total_bytes > 0 {
                format!("{} / {}", bytes(drv.free_bytes), bytes(drv.total_bytes))
            } else {
                tr("Removable").to_string()
            };
            ui.text(&super::ai::fit_line(ui, &title, r.w, 12.6, 700), rect(r.x, r.y + 4.0, r.w, 17.0), 12.6, 700, c.text);
            ui.text(&cap, rect(r.x, r.y + 21.0, r.w, 15.0), 11.0, 500, c.dim);
        }
        if let Some((letter, apps)) = &st.usb_locked {
            let warn_r = a.cut_top(38.0).inset(0.0, 2.0);
            ui.p.fill(warn_r, 11.0, c.warn.alpha(if c.dark { 0.16 } else { 0.12 }));
            ui.p.stroke(warn_r, 11.0, 1.0, c.warn.alpha(0.45));
            let mut wi = warn_r.inset(10.0, 0.0);
            if let Some(app) = apps.first() {
                let end_lbl = tr("End task");
                let ew = (ui.p.measure(end_lbl, 11.0, 700).ceil() + 18.0).max(66.0);
                let eb = wi.cut_right(ew).center(ew, 22.0);
                ui.p.fill(eb, 11.0, c.bad);
                ui.center(end_lbl, eb, 11.0, 700, ink_on(c.bad));
                ui.spot(eb, end_lbl, 11.0, Act::EndProcess(app.pid));
                wi.cut_right(6.0);
                let names: String = apps.iter().take(2).map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
                let msg = format!("{letter}: · {} {names}", tr("In use by"));
                ui.text(&super::ai::fit_line(ui, &msg, wi.w, 11.4, 600), wi, 11.4, 600, c.warn);
            }
        }
        ui.section_break(a.y + 5.0);
        a.cut_top(10.0);
    }

    // Quick | Deep sliding segmented tab (`ui.tab_pill` + `ui.tab_spot` via `ui.segments`).
    let mode_tabs = [
        (tr("Quick").to_string(), st.disk_mode == DiskMode::Quick, Act::DiskSetMode(DiskMode::Quick)),
        (tr("Deep").to_string(), st.disk_mode == DiskMode::Deep, Act::DiskSetMode(DiskMode::Deep)),
    ];
    ui.segments(a.cut_top(34.0), &mode_tabs);
    a.cut_top(8.0);

    // Checklist header + Select all toggle scoped to the active Quick/Deep tab.
    let mut lh = a.cut_top(26.0);
    let vis_targets = visible_disk_targets(st);
    let vis_kinds = visible_disk_kinds(st);
    let total_targets = if !st.disk_targets.is_empty() { vis_targets.len() } else { vis_kinds.len() };
    let all_on = if !st.disk_targets.is_empty() {
        !vis_targets.is_empty() && vis_targets.iter().all(|t| st.disk_target_selected.contains(&t.id))
    } else {
        !vis_kinds.is_empty() && vis_kinds.iter().all(|k| st.disk_selected.contains(k))
    };
    let sa_lbl = if all_on { tr("Deselect all") } else { tr("Select all") };
    let saw = ui.p.measure(sa_lbl, 11.2, 700).ceil() + 18.0;
    let sa_r = lh.cut_right(saw).center(saw, 22.0);
    ui.p.fill(sa_r, 11.0, c.card);
    ui.center(sa_lbl, sa_r, 11.2, 700, c.accent);
    ui.spot(sa_r, sa_lbl, 11.0, Act::DiskSelectAll(!all_on));
    let list_title = if st.disk_mode == DiskMode::Deep {
        tr("Deeper cleanup")
    } else {
        tr("Safe to clean")
    };
    ui.text(list_title, lh.inset(4.0, 0.0), 12.2, 700, c.dim);

    if st.disk_loading && st.disk_targets.is_empty() && st.disk_summary.is_none() {
        ui.empty(a, g::DISK, tr("Scanning caches…"), "");
    } else {
        ui.out.body = Some((a, (total_targets as f32 * CAT_ROW_H + 6.0).max(a.h)));
    }
}

pub fn disk_body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();

    if !st.disk_targets.is_empty() {
        for t in visible_disk_targets(st) {
            let row = a.cut_top(CAT_ROW_H).inset(0.0, 3.0);
            let on = st.disk_target_selected.contains(&t.id);
            let lbl = cleanup_label(t.kind);
            ui.card(row);
            ui.spot(row, lbl, c.card_radius, Act::DiskToggleTarget(t.id.clone())).role = Role::Toggle(on);

            let mut r = row.inset(12.0, 0.0);
            let chk = r.cut_left(24.0).center(20.0, 20.0);
            ui.out.sprites.push(Sprite {
                key: format!("disk:chk:{}", t.id),
                r: chk,
                draw: Drawn::CheckDot { checked: on, bg: if on { c.accent } else { c.faint }, fg: c.on_accent },
                magnify: false,
                delay_ms: 0,
            });
            r.cut_left(10.0);
            let size_txt = if t.bytes == 0 { "0 B".to_string() } else { bytes(t.bytes) };
            let sw = ui.p.measure(&size_txt, 12.8, 700).ceil() + 8.0;
            ui.right(&size_txt, r.cut_right(sw), 12.8, 700, if t.bytes > 0 { c.text } else { c.faint });
            r.cut_right(8.0);
            ui.text(&super::ai::fit_line(ui, lbl, r.w, 13.2, 700), rect(r.x, r.y + 7.0, r.w, 19.0), 13.2, 700, c.text);
            let sub = if t.file_count == 0 {
                tr("Empty").to_string()
            } else {
                lumo_core::i18n::plural(t.file_count, "item", "items")
            };
            ui.text(&sub, rect(r.x, r.y + 26.0, r.w, 16.0), 11.4, 500, c.dim);
        }
        return;
    }

    for kind in visible_disk_kinds(st) {
        let row = a.cut_top(CAT_ROW_H).inset(0.0, 3.0);
        let on = st.disk_selected.contains(&kind);
        let (sz, count) = st
            .disk_summary
            .as_ref()
            .and_then(|s| s.categories.iter().find(|x| x.kind == kind))
            .map_or((0, 0), |x| (x.bytes, x.file_count));
        let lbl = cleanup_label(kind);
        ui.card(row);
        ui.spot(row, lbl, c.card_radius, Act::DiskToggle(kind)).role = Role::Toggle(on);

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
        let sw = ui.p.measure(&size_txt, 12.8, 700).ceil() + 8.0;
        ui.right(&size_txt, r.cut_right(sw), 12.8, 700, if sz > 0 { c.text } else { c.faint });
        r.cut_right(8.0);
        ui.text(&super::ai::fit_line(ui, lbl, r.w, 13.2, 700), rect(r.x, r.y + 7.0, r.w, 19.0), 13.2, 700, c.text);
        let sub = if count == 0 {
            tr("Empty").to_string()
        } else {
            lumo_core::i18n::plural(count, "item", "items")
        };
        ui.text(&sub, rect(r.x, r.y + 26.0, r.w, 16.0), 11.4, 500, c.dim);
    }
}
