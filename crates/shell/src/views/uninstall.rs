//! On-demand App Uninstaller & Force Uninstaller modal (`What::Uninstall`).
//! Airy, zero-slop Apple/Linear restraint: crisp app header, quiet safety toggles, calm inline
//! process/UAC notes, hairline remnant checklist, true GPU indeterminate M3 `WavyBar`, and an
//! in-place animated green-check celebration on completion.
use crate::state::*;
use crate::ui::*;
use smooth_compose::{Align, TextStyle};
use smooth_core::i18n::{plural, tr};
use smooth_core::{rect, Rect};
use smooth_platform::uninstall::{RemnantKind, UninstallPlan, UninstallStage};

const W: f32 = 448.0;
const PAD: f32 = 20.0;
const REMNANT_ROW: f32 = 50.0;

fn fit_line(ui: &Ui, text: &str, max_w: f32, size: f32, weight: u16) -> String {
    let budget = (max_w - 4.0).max(20.0);
    if ui.p.measure(text, size, weight) <= budget {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut cand: String = chars[..mid].iter().collect();
        cand.push('…');
        if ui.p.measure(&cand, size, weight) <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    while out.ends_with(' ') {
        out.pop();
    }
    out.push('…');
    out
}

fn fit_path_tail(ui: &Ui, path: &str, max_w: f32, size: f32, weight: u16) -> String {
    let budget = (max_w - 4.0).max(24.0);
    if ui.p.measure(path, size, weight) <= budget {
        return path.to_string();
    }
    let chars: Vec<char> = path.chars().collect();
    let len = chars.len();
    let (mut lo, mut hi) = (1usize, len);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut cand = String::from("…");
        cand.extend(chars[len - mid..].iter());
        if ui.p.measure(&cand, size, weight) <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out = String::from("…");
    out.extend(chars[len - lo..].iter());
    out
}

fn remnant_kind_label(kind: RemnantKind) -> &'static str {
    match kind {
        RemnantKind::InstallDir => tr("Install"),
        RemnantKind::AppData | RemnantKind::ProgramData => tr("Data"),
        RemnantKind::Shortcut => tr("Shortcut"),
        RemnantKind::RegistryKey => tr("Registry"),
        RemnantKind::StartupValue => tr("Startup"),
    }
}

fn stage_label(stage: UninstallStage) -> &'static str {
    match stage {
        UninstallStage::Inspecting => tr("Scanning files, locks & remnants…"),
        UninstallStage::ClosingProcesses => tr("Closing running processes…"),
        UninstallStage::RunningUninstaller => tr("Running uninstaller…"),
        UninstallStage::CleaningRemnants => tr("Cleaning leftover files…"),
        UninstallStage::Elevating => tr("Waiting for administrator approval…"),
        UninstallStage::Done => tr("Finishing up…"),
        UninstallStage::Failed => tr("Uninstall failed"),
    }
}

fn remnants_height(plan: &UninstallPlan) -> f32 {
    if plan.remnants.is_empty() {
        56.0
    } else {
        (plan.remnants.len() as f32 * REMNANT_ROW + 4.0).clamp(56.0, 210.0)
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let Some(u) = &st.uninstall else {
        return (W, 200.0);
    };
    let h = if u.inspecting {
        PAD + 44.0 + 16.0 + 114.0 + PAD
    } else if u.running {
        PAD + 44.0 + 16.0 + 124.0 + PAD
    } else if let Some(rep) = &u.report {
        let extra = if rep.scheduled_reboot > 0 { 32.0 } else { 0.0 };
        PAD + 156.0 + extra + 16.0 + 38.0 + PAD
    } else if let Some(plan) = &u.plan {
        let protected_h = if plan.is_protected { 44.0 + 10.0 } else { 0.0 };
        let options_h = 98.0 + 10.0;
        let lock_h = if !plan.locking_procs.is_empty() { 26.0 + 8.0 } else { 0.0 };
        let uac_h = if plan.needs_elevation { 24.0 + 8.0 } else { 0.0 };
        let list_head_h = 22.0 + 6.0;
        let list_h = remnants_height(plan);
        let foot_h = 14.0 + 38.0;
        PAD + 44.0 + 14.0 + protected_h + options_h + lock_h + uac_h + list_head_h + list_h + foot_h + PAD
    } else {
        220.0
    };
    (W.min(ctx.w - 24.0), h.min(ctx.h - 28.0))
}

fn draw_toggle_pill(ui: &Ui, r: Rect, on: bool, active_col: smooth_core::color::Color) {
    let c = ui.c;
    let rad = r.h / 2.0;
    ui.p.fill(r, rad, if on { active_col } else { c.track });
    let knob = (r.h - 6.0).max(10.0);
    let kx = if on { r.right() - knob * 0.5 - 3.0 } else { r.x + knob * 0.5 + 3.0 };
    ui.p.circle(kx, r.cy(), knob * 0.5, if on { ink_on(active_col) } else { c.dim });
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));
    let Some(u) = &st.uninstall else {
        ui.empty(a, g::DELETE, tr("Nothing selected"), "");
        return;
    };

    // State 3: Clean morphed completion / green-check celebration (calm centered layout).
    if let Some(rep) = &u.report {
        let mut foot = a.cut_bottom(38.0);
        a.cut_bottom(14.0);
        let _ = &mut foot;
        ui.button(foot, None, tr("Done"), Kind::Primary, Act::UninstallClose);

        let mut inner = a.inset(8.0, 4.0);
        let icon_slot = inner.cut_top(58.0).center(54.0, 54.0);
        if rep.ok {
            ui.success_check_badge("uninst:done:chk", icon_slot, c.good, ink_on(c.good));
        } else {
            let (glyph, col) = if rep.cancelled { (g::INFO, c.dim) } else { (g::WARNING_OCTAGON, c.bad) };
            ui.p.circle(icon_slot.cx(), icon_slot.cy(), 26.0, col.alpha(0.16));
            ui.p.icon(glyph, icon_slot, 24.0, col);
        }
        inner.cut_top(12.0);
        let heading = if rep.ok {
            tr("{} uninstalled").replace("{}", &u.app_name)
        } else if rep.cancelled {
            tr("Uninstall cancelled").to_string()
        } else {
            tr("Could not finish uninstall").to_string()
        };
        let heading_fit = fit_line(ui, &heading, inner.w, 17.0, 700);
        ui.center(&heading_fit, inner.cut_top(24.0), 17.0, 700, c.text);
        inner.cut_top(6.0);

        let summary = if rep.ok {
            let freed = if rep.freed_bytes > 0 {
                tr("Freed {}").replace("{}", &bytes(rep.freed_bytes))
            } else {
                tr("Removed cleanly").to_string()
            };
            if rep.removed_count > 0 {
                format!("{freed} · {}", plural(rep.removed_count as u64, "item removed", "items removed"))
            } else {
                freed
            }
        } else if !rep.message.is_empty() {
            rep.message.clone()
        } else {
            tr("No changes were made").to_string()
        };
        ui.p.text(
            &summary,
            inner.cut_top(36.0),
            TextStyle { size: 12.5, weight: 500, align: Align::Center, color: c.dim, wrap: true },
        );
        if rep.scheduled_reboot > 0 {
            inner.cut_top(4.0);
            ui.center(tr("Locked files scheduled for removal on next restart"), inner.cut_top(22.0), 11.5, 600, c.warn);
        }
        return;
    }

    // Header: App icon + bold app name + subtle path + close `×` (quiet `Force` indicator only when Force is ON).
    let mut head = a.cut_top(44.0);
    if !u.running {
        let close_r = head.cut_right(32.0).center(30.0, 30.0);
        ui.p.circle(close_r.cx(), close_r.cy(), 15.0, c.card);
        ui.p.icon(g::CLOSE, close_r, 14.0, c.text);
        ui.spot(close_r, tr("Close"), 15.0, Act::UninstallClose).tip = Some(tr("Close").into());
        head.cut_right(8.0);
    }

    let icon_key = st.cfg.bar.icons.get(&u.app_id).cloned().unwrap_or_else(|| u.app_id.clone());
    let icon_r = head.cut_left(40.0).center(38.0, 38.0);
    ui.picture(&IconRef::App(icon_key), icon_r);
    head.cut_left(12.0);

    if u.force {
        let mode_lbl = tr("Force");
        let mw = ui.p.measure(mode_lbl, 11.0, 700).ceil() + 18.0;
        let badge_r = head.cut_right(mw).center(mw, 22.0);
        ui.p.fill(badge_r, 11.0, c.bad.alpha(0.16));
        ui.center(mode_lbl, badge_r, 11.0, 700, c.bad);
        head.cut_right(8.0);
    }

    let app_title = fit_line(ui, &u.app_name, head.w, 16.5, 700);
    ui.enter_heading("uninst:hdr:title", app_title, rect(head.x, head.y + 1.0, head.w, 22.0), 16.5, 700, c.text, Align::Left);
    let sub_raw = u
        .plan
        .as_ref()
        .and_then(|p| p.install_dir.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(tr("App uninstaller"));
    let sub_fit = fit_path_tail(ui, sub_raw, head.w, 11.5, 500);
    ui.enter_text_line("uninst:hdr:sub", sub_fit, rect(head.x, head.y + 24.0, head.w, 17.0), 11.5, 500, c.dim, Align::Left, 1);

    a.cut_top(14.0);

    // State 1 & 2: Scanning or Running with bold true GPU indeterminate M3 Expressive `WavyBar` (`value = -1.0`).
    if u.inspecting || u.running {
        let card_h = if u.running { 124.0 } else { 114.0 };
        let card = a.cut_top(card_h);
        ui.card(card);
        let mut inner = card.inset(18.0, 16.0);
        let col = if u.force { c.bad } else { c.accent };
        let title = if u.inspecting {
            tr("Scanning files, locks & remnants…")
        } else {
            stage_label(u.stage)
        };
        let sub = if u.inspecting {
            tr("Checking install folder, running apps & leftover data")
        } else if !u.detail.trim().is_empty() {
            u.detail.as_str()
        } else {
            tr("Please wait while Lumo removes selected items")
        };
        ui.p.icon(if u.force { g::FORCE_UNINSTALL } else { g::DELETE }, inner.cut_top(24.0), 21.0, col);
        inner.cut_top(6.0);
        ui.center(title, inner.cut_top(20.0), 14.0, 700, c.text);
        let sub_fit = fit_line(ui, sub, inner.w, 11.8, 500);
        ui.center(&sub_fit, inner.cut_top(18.0), 11.8, 500, c.dim);
        inner.cut_top(10.0);
        let wave = inner.cut_top(16.0).inset(6.0, 0.0);
        ui.wavy_progress("uninst:busy", wave, -1.0, col, c.track, true);
        return;
    }

    // State 4: Calm interactive plan review.
    let Some(plan) = &u.plan else {
        ui.empty(a, g::DELETE, tr("Unable to inspect app"), "");
        return;
    };

    if plan.is_protected {
        let warn = a.cut_top(44.0);
        let mut wr = warn.inset(4.0, 4.0);
        ui.p.icon(g::WARNING_OCTAGON, wr.cut_left(22.0), 18.0, c.bad);
        wr.cut_left(10.0);
        ui.text(tr("Protected system app"), rect(wr.x, wr.y, wr.w, 18.0), 13.0, 700, c.bad);
        ui.text(tr("Windows core components cannot be uninstalled"), rect(wr.x, wr.y + 18.0, wr.w, 16.0), 11.5, 500, c.dim);
        a.cut_top(10.0);
    }

    // Quiet toggles card.
    let opts = a.cut_top(98.0);
    ui.card(opts);
    let mut oi = opts.inset(14.0, 5.0);
    let r1 = oi.cut_top(43.0);
    {
        let mut row = r1;
        ui.p.icon(g::FORCE_UNINSTALL, row.cut_left(22.0), 17.0, if u.force { c.bad } else { c.dim });
        row.cut_left(10.0);
        let sw = row.cut_right(42.0).center(40.0, 22.0);
        draw_toggle_pill(ui, sw, u.force, c.bad);
        row.cut_right(10.0);
        ui.text(tr("Force uninstall"), rect(row.x, row.y + 3.0, row.w, 19.0), 13.0, 600, if u.force { c.bad } else { c.text });
        let sub = fit_line(ui, tr("Close locking apps & remove stubborn leftovers"), row.w, 11.2, 500);
        ui.text(&sub, rect(row.x, row.y + 22.0, row.w, 16.0), 11.2, 500, c.dim);
        ui.spot(r1, tr("Force uninstall"), 10.0, Act::UninstallToggleForce).role = Role::Toggle(u.force);
    }
    ui.p.fill(rect(opts.x + 14.0, r1.bottom() + 1.0, opts.w - 28.0, 1.0), 0.0, c.line);
    oi.cut_top(2.0);
    let r2 = oi.cut_top(43.0);
    {
        let mut row = r2;
        ui.p.icon(g::DELETE, row.cut_left(22.0), 17.0, if u.recycle_bin { c.accent } else { c.dim });
        row.cut_left(10.0);
        let sw = row.cut_right(42.0).center(40.0, 22.0);
        draw_toggle_pill(ui, sw, u.recycle_bin, c.accent);
        row.cut_right(10.0);
        ui.text(tr("Move to Recycle Bin"), rect(row.x, row.y + 3.0, row.w, 19.0), 13.0, 600, c.text);
        let sub = fit_line(ui, tr("Keep files recoverable instead of permanent delete"), row.w, 11.2, 500);
        ui.text(&sub, rect(row.x, row.y + 22.0, row.w, 16.0), 11.2, 500, c.dim);
        ui.spot(r2, tr("Move to Recycle Bin"), 10.0, Act::UninstallToggleRecycle).role = Role::Toggle(u.recycle_bin);
    }
    a.cut_top(10.0);

    // Calm inline locking-process note (no loud orange slab!).
    if !plan.locking_procs.is_empty() {
        let mut br = a.cut_top(26.0).inset(4.0, 0.0);
        let tint = if u.force { c.bad } else { c.warn };
        ui.p.icon(g::WARNING_OCTAGON, br.cut_left(18.0), 15.0, tint);
        br.cut_left(8.0);
        let count_hdr = plural(plan.locking_procs.len() as u64, "running process", "running processes");
        let names = plan.locking_procs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
        let line = format!("{count_hdr} · {names}");
        let line_fit = fit_line(ui, &line, br.w, 12.0, 600);
        ui.text(&line_fit, br, 12.0, 600, tint);
        a.cut_top(8.0);
    }

    // Calm inline UAC admin shield notice when needed.
    if plan.needs_elevation {
        let mut ur = a.cut_top(24.0).inset(4.0, 0.0);
        ui.p.icon(g::SHIELD, ur.cut_left(18.0), 14.5, c.accent);
        ur.cut_left(8.0);
        ui.text(tr("Administrator approval (UAC) required"), ur, 11.8, 600, c.dim);
        a.cut_top(8.0);
    }

    // Footer buttons pinned at bottom.
    let mut foot = a.cut_bottom(38.0);
    a.cut_bottom(14.0);
    let cancel_w = (ui.p.measure(tr("Cancel"), 13.0, 600).ceil() + 34.0).max(96.0);
    ui.button(foot.cut_left(cancel_w), None, tr("Cancel"), Kind::Normal, Act::UninstallClose);
    foot.cut_left(10.0);
    let cta_lbl = if u.force { tr("Force uninstall") } else { tr("Uninstall") };
    let cta_col = if plan.is_protected {
        c.track
    } else if u.force {
        c.bad
    } else {
        c.accent
    };
    let cta_fg = if plan.is_protected { c.faint } else { ink_on(cta_col) };
    ui.p.fill(foot, foot.h / 2.0, cta_col);
    let cta_tw = ui.p.measure(cta_lbl, 13.5, 700).ceil() + 24.0;
    let mut cr = foot.center(cta_tw.min(foot.w - 16.0), foot.h);
    ui.p.icon(if u.force { g::FORCE_UNINSTALL } else { g::DELETE }, cr.cut_left(18.0), 15.5, cta_fg);
    cr.cut_left(6.0);
    ui.text(cta_lbl, cr, 13.5, 700, cta_fg);
    if !plan.is_protected {
        ui.spot(foot, cta_lbl, foot.h / 2.0, Act::UninstallRun);
    }

    // Section heading + total selected bytes.
    let mut lhead = a.cut_top(22.0);
    a.cut_top(6.0);
    let sel_bytes: u64 = plan.remnants.iter().filter(|r| r.selected).map(|r| r.bytes).sum();
    let total_lbl = if sel_bytes > 0 {
        tr("{} to free").replace("{}", &bytes(sel_bytes))
    } else {
        tr("{} selected").replace("{}", &plan.remnants.iter().filter(|r| r.selected).count().to_string())
    };
    let tw = ui.p.measure(&total_lbl, 12.0, 700).ceil() + 6.0;
    ui.right(&total_lbl, lhead.cut_right(tw), 12.0, 700, if u.force { c.bad } else { c.accent });
    ui.text(tr("Files & remnants"), lhead, 12.2, 700, c.dim);

    ui.card(a);
    let inner = a.inset(4.0, 2.0);
    let body_h = if plan.remnants.is_empty() {
        inner.h.max(52.0)
    } else {
        (plan.remnants.len() as f32 * REMNANT_ROW).max(inner.h)
    };
    ui.out.body = Some((inner, body_h));
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let Some(plan) = st.uninstall.as_ref().and_then(|u| u.plan.as_ref()) else {
        return;
    };
    if plan.remnants.is_empty() {
        ui.center(tr("No leftover files detected"), rect(a.x, a.y, a.w, 52.0), 12.5, 500, c.dim);
        return;
    }
    let force = st.uninstall.as_ref().is_some_and(|u| u.force);
    let accent = if force { c.bad } else { c.accent };
    let total = plan.remnants.len();
    for (idx, rem) in plan.remnants.iter().enumerate() {
        let row = a.cut_top(REMNANT_ROW);
        if !ui.p.sees(row) {
            continue;
        }
        let s = ui.spot(row.inset(2.0, 2.0), &rem.path, 10.0, Act::UninstallToggleRemnant(idx));
        s.role = Role::Toggle(rem.selected);
        s.tip = Some(rem.path.clone());

        let mut inner = row.inset(10.0, 6.0);
        ui.p.icon(if rem.selected { g::CHECK_SQUARE } else { g::SQUARE }, inner.cut_left(22.0), 16.5, if rem.selected { accent } else { c.faint });
        inner.cut_left(8.0);

        let sz_txt = if rem.bytes > 0 { bytes(rem.bytes) } else { "—".into() };
        let sw = ui.p.measure(&sz_txt, 12.0, 600).ceil() + 8.0;
        ui.right(&sz_txt, inner.cut_right(sw), 12.0, 600, if rem.selected { c.text } else { c.dim });
        inner.cut_right(6.0);

        let kind_lbl = remnant_kind_label(rem.kind);
        let mut top = rect(inner.x, inner.y, inner.w, 17.0);
        ui.text(kind_lbl, top.cut_left(ui.p.measure(kind_lbl, 11.2, 700).ceil() + 6.0), 11.2, 700, if rem.selected { c.text } else { c.dim });
        if rem.needs_elevation {
            ui.p.icon(g::SHIELD, top.cut_left(14.0), 11.5, c.accent);
        }
        let path_fit = fit_path_tail(ui, &rem.path, inner.w, 11.5, 500);
        ui.text(&path_fit, rect(inner.x, inner.y + 18.0, inner.w, 17.0), 11.5, 500, c.dim);

        if idx + 1 < total {
            ui.p.fill(rect(row.x + 12.0, row.bottom() - 0.5, row.w - 24.0, 1.0), 0.0, c.line);
        }
    }
}
