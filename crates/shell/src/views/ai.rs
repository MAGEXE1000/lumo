//! Dedicated AI Hub panel (`What::Ai`): multi-account AI status & usage limits across
//! Antigravity, Claude, Codex, GitHub Copilot, Gemini, Cursor, T3 Code, and Custom sources,
//! with authentic original app icons, live GPU orbiting rings & thinking dots while working,
//! and calm smooth progress bars at rest (0% idle GPU/CPU).
use super::bar::{limit, load_color, load_track, percent, utc};
use crate::state::*;
use crate::ui::*;
use lumo_compose::{Align, TextStyle};
use lumo_core::config::{AiAuthKind, AiProvider};
use lumo_core::i18n::{span, tr};
use lumo_core::{rect, Rect};
use lumo_platform::ai_accounts::AccountStatus;

const W: f32 = 438.0;
const PAD: f32 = 16.0;
const HEAD_H: f32 = 36.0;
const CARD_GAP: f32 = 10.0;

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let entries = merged_cards(st);
    let mut content_h = if entries.is_empty() {
        190.0
    } else {
        entries.iter().map(card_height).sum::<f32>() + CARD_GAP * entries.len().saturating_sub(1) as f32 + 6.0
    };
    if st.ai_device_flow.is_some() {
        content_h += 116.0;
    }
    if st.ai_connect.is_some() {
        content_h += 210.0;
    }
    let h = (PAD + HEAD_H + 12.0 + content_h + PAD).clamp(276.0, 560.0);
    (W.min(ctx.w - 24.0), h.min(ctx.h - 48.0))
}

struct AiCardEntry {
    id: String,
    brand: Brand,
    provider: AiProvider,
    label: String,
    handle: String,
    enabled: bool,
    installed: bool,
    running: bool,
    working: bool,
    active_count: u32,
    plan: Option<lumo_core::usage::Plan>,
    error: Option<String>,
    is_configured: bool,
}

fn merged_cards(st: &State) -> Vec<AiCardEntry> {
    let mut out: Vec<AiCardEntry> = Vec::new();
    if !st.ai_accounts_status.is_empty() {
        for s in &st.ai_accounts_status {
            let enabled = st
                .cfg
                .ai
                .connections
                .iter()
                .find(|c| c.id == s.account_id)
                .is_none_or(|c| c.enabled);
            out.push(AiCardEntry {
                id: s.account_id.clone(),
                brand: brand_for_ai(s.provider),
                provider: s.provider,
                label: if s.label.trim().is_empty() {
                    s.provider.display_name().to_string()
                } else {
                    s.label.clone()
                },
                handle: s.handle.clone(),
                enabled,
                installed: s.installed,
                running: s.running,
                working: s.working,
                active_count: s.active_count,
                plan: s.plan.clone(),
                error: s.error.clone(),
                is_configured: true,
            });
        }
    } else if !st.cfg.ai.connections.is_empty() {
        for c in &st.cfg.ai.connections {
            out.push(AiCardEntry {
                id: c.id.clone(),
                brand: brand_for_ai(c.provider),
                provider: c.provider,
                label: if c.label.trim().is_empty() {
                    c.provider.display_name().to_string()
                } else {
                    c.label.clone()
                },
                handle: c.handle.clone(),
                enabled: c.enabled,
                installed: true,
                running: false,
                working: false,
                active_count: 0,
                plan: st.accounts.iter().find(|p| p.id == c.id).cloned(),
                error: None,
                is_configured: true,
            });
        }
    } else {
        for p in &st.accounts {
            let brand = Brand::from_name(&p.maker);
            out.push(AiCardEntry {
                id: p.id.clone(),
                brand,
                provider: AiProvider::Custom,
                label: p.name.clone(),
                handle: if p.maker != p.name { p.maker.clone() } else { String::new() },
                enabled: true,
                installed: true,
                running: false,
                working: false,
                active_count: 0,
                plan: Some(p.clone()),
                error: None,
                is_configured: false,
            });
        }
    }
    // Sort working accounts cleanly to the top while preserving user order within each tier.
    out.sort_by_key(|e| (!e.working, !e.enabled));
    out
}

fn card_height(e: &AiCardEntry) -> f32 {
    let mut h = 58.0; // header row with icon + title/handle + status pill
    if let Some(p) = &e.plan {
        let win_n = p.windows.len().clamp(1, 3);
        h += 8.0 + win_n as f32 * 34.0;
    } else if e.working {
        h += 24.0;
    }
    if e.error.is_some() {
        h += 24.0;
    }
    h + 12.0
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    // Header: bold AI + live Working badge + Refresh + Accounts button.
    let mut head = a.cut_top(HEAD_H);
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);

    let acc_lbl = tr("Accounts");
    let acc_w = (ui.p.measure(acc_lbl, 11.8, 700).ceil() + 44.0).clamp(96.0, 152.0);
    let acc_r = head.cut_right(acc_w).center(acc_w, 30.0);
    ui.p.fill(acc_r, 15.0, c.card);
    let mut ai_btn = acc_r.inset(10.0, 0.0);
    ui.p.icon(g::USER_PLUS, ai_btn.cut_left(15.0), 14.0, c.accent);
    ai_btn.cut_left(6.0);
    ui.text(acc_lbl, ai_btn, 11.8, 700, c.text);
    ui.spot(acc_r, acc_lbl, 15.0, Act::OpenAccounts(AccountsTab::Ai)).tip = Some(tr("Manage accounts").into());
    head.cut_right(6.0);

    let ref_r = head.cut_right(30.0).center(30.0, 30.0);
    ui.p.circle(ref_r.cx(), ref_r.cy(), 15.0, c.card);
    ui.p.icon(g::REFRESH, ref_r, 14.5, c.text);
    ui.spot(ref_r, tr("Refresh"), 15.0, Act::AiRefreshNow).tip = Some(tr("Refresh").into());
    head.cut_right(8.0);

    ui.back_button(&mut head, Act::PanelBack);

    let title_s = tr("AI");
    let title_w = ui.p.measure(title_s, 18.0, 800).ceil() + 6.0;
    ui.enter_heading("ai:hdr:title", title_s, head.cut_left(title_w), 18.0, 800, c.text, Align::Left);

    if st.ai_any_working && head.w >= 86.0 {
        head.cut_left(8.0);
        let wl = tr("Working");
        let w_tw = ui.p.measure(wl, 11.2, 700).ceil();
        let pill_w = (w_tw + 46.0).min(head.w);
        let pill = head.cut_left(pill_w).center(pill_w, 22.0);
        ui.p.fill(pill, 11.0, c.accent.alpha(if c.dark { 0.22 } else { 0.14 }));
        let mut pi = pill.inset(8.0, 0.0);
        let dots_r = pi.cut_left(20.0).center(20.0, 10.0);
        ui.ai_thinking_dots("ai:hdr:dots", dots_r, c.accent, true);
        pi.cut_left(5.0);
        ui.text(wl, pi, 11.2, 700, c.accent);
    }

    // Active GitHub Copilot Device Flow card if waiting for browser authorization.
    if let Some(df) = &st.ai_device_flow {
        let box_r = a.cut_top(104.0);
        a.cut_top(10.0);
        draw_device_flow_card(ui, box_r, df);
    }

    let entries = merged_cards(st);
    if entries.is_empty() && st.ai_connect.is_none() {
        draw_empty_ai(ui, a);
        return;
    }

    let total_h = entries.iter().map(card_height).sum::<f32>()
        + CARD_GAP * entries.len().saturating_sub(1) as f32
        + 6.0;
    ui.out.body = Some((a, total_h.max(a.h)));
}

pub fn body(ui: &mut Ui) {
    let st = ui.st;
    let entries = merged_cards(st);
    if entries.is_empty() {
        return;
    }
    let mut a = ui.p.area();
    for (idx, entry) in entries.iter().enumerate() {
        let h = card_height(entry);
        let slot = a.cut_top(h + CARD_GAP);
        let card = rect(slot.x, slot.y, slot.w, h);
        draw_ai_card(ui, card, entry);
        if idx + 1 < entries.len() {
            ui.section_break(card.bottom() + CARD_GAP * 0.5);
        }
    }
}

fn draw_ai_card(ui: &mut Ui, card: Rect, e: &AiCardEntry) {
    let (st, c) = (ui.st, ui.c);
    let rad = c.card_radius.clamp(13.0, 17.0);
    let b_col = brand_color(e.brand);
    ui.p.fill(card, rad, c.card);
    if e.working {
        ui.p.stroke(card, rad, 1.35, b_col.alpha(if c.dark { 0.65 } else { 0.55 }));
    } else {
        ui.p.stroke(card, rad, 1.0, c.line.alpha(if c.dark { 0.5 } else { 0.7 }));
    }

    let mut r = card.inset(14.0, 12.0);
    let mut top = r.cut_top(38.0);

    // Original app icon (`26×26`) inside a crisp 38×38 badge; wraps in live GPU orbiting ring when working!
    let icon_slot = top.cut_left(38.0).center(38.0, 38.0);
    if e.working {
        ui.ai_orbit_ring(format!("ai:card:orbit:{}", e.id), icon_slot, b_col, true);
        if e.brand == Brand::Copilot {
            draw_brand(ui.p, icon_slot.center(22.0, 22.0), e.brand);
        } else {
            draw_app_brand(ui.p, st, icon_slot.center(22.0, 22.0), e.brand);
        }
    } else {
        ui.p.fill(icon_slot, 12.0, b_col.alpha(if c.dark { 0.14 } else { 0.10 }));
        if e.brand == Brand::Copilot {
            draw_brand(ui.p, icon_slot.center(24.0, 24.0), e.brand);
        } else {
            draw_app_brand(ui.p, st, icon_slot.center(24.0, 24.0), e.brand);
        }
    }
    top.cut_left(11.0);

    // Right status pill: animated thinking dots (`Working`), or calm status / quick connect.
    if e.working {
        let lbl = if e.active_count > 1 {
            format!("{} · {}", tr("Working"), e.active_count)
        } else {
            tr("Working").to_string()
        };
        let lw = ui.p.measure(&lbl, 11.2, 700).ceil();
        let pw = (lw + 46.0).min(144.0);
        let pill = top.cut_right(pw).center(pw, 24.0);
        ui.p.fill(pill, 12.0, b_col.alpha(if c.dark { 0.22 } else { 0.14 }));
        let mut pi = pill.inset(8.0, 0.0);
        let dr = pi.cut_left(18.0).center(18.0, 10.0);
        ui.ai_thinking_dots(format!("ai:card:dots:{}", e.id), dr, b_col, true);
        pi.cut_left(5.0);
        ui.text(&lbl, pi, 11.2, 700, b_col);
        top.cut_right(8.0);
    } else if !e.enabled {
        let lbl = tr("Off");
        let pw = ui.p.measure(lbl, 11.0, 600).ceil() + 18.0;
        let pill = top.cut_right(pw).center(pw, 22.0);
        ui.p.fill(pill, 11.0, c.well);
        ui.center(lbl, pill, 11.0, 600, c.faint);
        if e.is_configured {
            ui.spot(pill, lbl, 11.0, Act::AiToggleAccount(e.id.clone()));
        }
        top.cut_right(8.0);
    } else if let Some(main_w) = e.plan.as_ref().and_then(|p| p.main(st.cfg.ai.number, utc(st))) {
        let v = main_w.used / 100.0;
        let shown = st.cfg.ai.shown(v);
        let pct_s = percent(shown);
        let col = load_color(&c, v);
        let pw = (ui.p.measure(&pct_s, 12.0, 700).ceil() + 18.0).max(46.0);
        let pill = top.cut_right(pw).center(pw, 24.0);
        ui.p.fill(pill, 12.0, col.alpha(if c.dark { 0.18 } else { 0.13 }));
        ui.center(&pct_s, pill, 12.0, 700, col);
        top.cut_right(8.0);
    } else if e.running || e.installed {
        let lbl = if e.running { tr("Running") } else { tr("Connected") };
        let pw = ui.p.measure(lbl, 11.0, 600).ceil() + 18.0;
        let pill = top.cut_right(pw).center(pw, 22.0);
        ui.p.fill(pill, 11.0, c.good.alpha(if c.dark { 0.18 } else { 0.12 }));
        ui.center(lbl, pill, 11.0, 600, c.good);
        top.cut_right(8.0);
    }

    let name_line = fit_line(ui, &e.label, top.w, 14.2, 700);
    ui.text(&name_line, rect(top.x, top.y + 1.0, top.w, 20.0), 14.2, 700, if e.enabled { c.text } else { c.dim });
    let sub_raw = if !e.handle.is_empty() {
        format!("{} · {}", e.provider.display_name(), e.handle)
    } else {
        e.provider.display_name().to_string()
    };
    let sub_line = fit_line(ui, &sub_raw, top.w, 11.5, 500);
    ui.text(&sub_line, rect(top.x, top.y + 20.0, top.w, 16.0), 11.5, 500, c.dim);

    // Usage windows: M3 Expressive WavyBar when working, crisp smooth bar when idle!
    if let Some(p) = &e.plan {
        let now_u = utc(st);
        r.cut_top(8.0);
        for (wi, w) in p.windows.iter().take(3).enumerate() {
            let mut row = r.cut_top(34.0);
            let top_txt = row.cut_top(16.0);
            let v = (w.used / 100.0).clamp(0.0, 1.0);
            let shown = st.cfg.ai.shown(v);
            let right_txt = if w.resets_at > now_u {
                format!("{} · {}", limit(&st.cfg.ai, w.used), span(w.resets_at - now_u))
            } else {
                limit(&st.cfg.ai, w.used)
            };
            let rw = (ui.p.measure(&right_txt, 11.2, 600).ceil() + 6.0).min(top_txt.w * 0.65);
            let label_r = rect(top_txt.x, top_txt.y, (top_txt.w - rw - 6.0).max(20.0), top_txt.h);
            ui.text(&fit_line(ui, &w.label, label_r.w, 11.5, 600), label_r, 11.5, 600, c.dim);
            ui.right(&right_txt, rect(top_txt.right() - rw, top_txt.y, rw, top_txt.h), 11.2, 600, c.text);

            row.cut_top(3.0);
            let bar_col = if v > 0.8 { load_color(&c, v) } else { b_col };
            let track_col = load_track(&c, v);
            if e.working && wi == 0 {
                let wave_r = rect(row.x, row.y, row.w, 13.0);
                ui.wavy_progress(format!("ai:wave:{}", e.id), wave_r, shown, bar_col, track_col, true);
            } else {
                let bar = rect(row.x, row.y + 3.0, row.w, 6.5);
                ui.p.fill(bar, 3.25, track_col);
                let fw = (bar.w * shown).max(if shown > 0.01 { 6.5 } else { 0.0 });
                if fw > 0.0 {
                    ui.p.fill(rect(bar.x, bar.y, fw, bar.h), 3.25, bar_col);
                }
            }
        }
    } else if e.working {
        r.cut_top(8.0);
        let wave_r = rect(r.x, r.y, r.w, 14.0);
        ui.wavy_progress(format!("ai:wave:ind:{}", e.id), wave_r, -1.0, b_col, c.track, true);
    }

    if let Some(err) = &e.error {
        r.cut_top(4.0);
        let err_r = r.cut_top(20.0);
        ui.text(&fit_line(ui, err, err_r.w, 11.0, 600), err_r, 11.0, 600, c.bad);
    }
}

fn draw_device_flow_card(ui: &mut Ui, r: Rect, df: &DeviceFlowState) {
    let c = ui.c;
    let rad = c.card_radius.clamp(13.0, 16.0);
    let col = brand_color(Brand::Copilot);
    ui.p.fill(r, rad, col.alpha(if c.dark { 0.14 } else { 0.10 }));
    ui.p.stroke(r, rad, 1.3, col.alpha(0.65));

    let mut inner = r.inset(14.0, 10.0);
    let mut top = inner.cut_top(24.0);
    let cancel_lbl = tr("Cancel");
    let cw = ui.p.measure(cancel_lbl, 11.0, 600).ceil() + 18.0;
    let cb = top.cut_right(cw).center(cw, 22.0);
    ui.p.fill(cb, 11.0, c.track);
    ui.center(cancel_lbl, cb, 11.0, 600, c.dim);
    ui.spot(cb, cancel_lbl, 11.0, Act::AiCancelDeviceFlow);

    draw_brand(ui.p, top.cut_left(20.0).center(18.0, 18.0), Brand::Copilot);
    top.cut_left(8.0);
    ui.text("GitHub Copilot", top, 13.5, 700, c.text);

    inner.cut_top(6.0);
    let mut mid = inner.cut_top(34.0);
    let copy_lbl = tr("Copy");
    let cpw = ui.p.measure(copy_lbl, 11.5, 700).ceil() + 24.0;
    let cpb = mid.cut_right(cpw).center(cpw, 28.0);
    ui.p.fill(cpb, 14.0, c.accent);
    ui.center(copy_lbl, cpb, 11.5, 700, c.on_accent);
    ui.spot(cpb, copy_lbl, 14.0, Act::Copy(df.user_code.clone()));
    mid.cut_right(8.0);
    ui.p.fill(mid, 10.0, c.well);
    ui.center(&df.user_code, mid, 16.5, 800, c.text);

    inner.cut_top(5.0);
    ui.text(&fit_line(ui, &df.status_msg, inner.w, 11.0, 500), inner, 11.0, 500, c.dim);
}

fn draw_empty_ai(ui: &mut Ui, r: Rect) {
    let c = ui.c;
    let rad = c.card_radius.clamp(14.0, 18.0);
    ui.p.fill(r, rad, c.card);
    ui.p.stroke(r, rad, 1.0, c.line);

    let brands = [Brand::Antigravity, Brand::Claude, Brand::Codex, Brand::Copilot, Brand::Gemini];
    let step = 34.0;
    let total_w = brands.len() as f32 * step - 6.0;
    let mut bx = r.cx() - total_w * 0.5;
    let by = r.y + 26.0;
    for b in brands {
        let slot = rect(bx, by, 28.0, 28.0);
        ui.p.fill(slot, 9.0, brand_color(b).alpha(if c.dark { 0.16 } else { 0.11 }));
        draw_brand(ui.p, slot.center(19.0, 19.0), b);
        bx += step;
    }

    ui.center(tr("Connect an AI account"), rect(r.x + 16.0, by + 42.0, r.w - 32.0, 22.0), 15.0, 700, c.text);
    ui.p.text(
        tr("Track live working status and usage limits in one place"),
        rect(r.x + 24.0, by + 66.0, r.w - 48.0, 34.0),
        TextStyle { size: 12.0, weight: 500, align: Align::Center, color: c.dim, wrap: true },
    );

    let btn_lbl = tr("Connect account");
    let bw = (ui.p.measure(btn_lbl, 13.0, 700).ceil() + 34.0).clamp(150.0, r.w - 48.0);
    let btn = rect(r.cx() - bw * 0.5, r.bottom() - 48.0, bw, 34.0);
    ui.p.fill(btn, 17.0, c.accent);
    ui.center(btn_lbl, btn, 13.0, 700, c.on_accent);
    ui.spot(btn, btn_lbl, 17.0, Act::OpenAccounts(AccountsTab::Ai));
}

/// Summary helper for `Island::Ai` on the floating bar.
pub fn bar_accounts(st: &State) -> Vec<(Brand, bool, Option<f32>)> {
    if !st.ai_accounts_status.is_empty() {
        let mut list: Vec<&AccountStatus> = st.ai_accounts_status.iter().collect();
        list.sort_by_key(|s| !s.working);
        return list
            .into_iter()
            .take(3)
            .map(|s| {
                let pct = s.plan.as_ref().and_then(|p| p.main(st.cfg.ai.number, utc(st))).map(|w| st.cfg.ai.shown(w.used / 100.0));
                (brand_for_ai(s.provider), s.working, pct)
            })
            .collect();
    }
    if !st.accounts.is_empty() {
        return st
            .accounts
            .iter()
            .take(3)
            .map(|p| {
                let pct = p.main(st.cfg.ai.number, utc(st)).map(|w| st.cfg.ai.shown(w.used / 100.0));
                (Brand::from_name(&p.maker), false, pct)
            })
            .collect();
    }
    st.ai_status
        .agents
        .iter()
        .filter(|a| a.working || a.running)
        .take(3)
        .map(|a| (Brand::from_name(&a.name), a.working, None))
        .collect()
}

pub(crate) fn fit_line(ui: &Ui, text: &str, max_w: f32, size: f32, weight: u16) -> String {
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

#[allow(dead_code)]
pub fn auth_label(a: AiAuthKind) -> &'static str {
    match a {
        AiAuthKind::LocalAuto => tr("Local"),
        AiAuthKind::ApiKey => tr("API key"),
        AiAuthKind::OAuthToken => tr("Token"),
        AiAuthKind::GitHubDevice => tr("GitHub sign-in"),
        AiAuthKind::CustomUrl => tr("Custom URL"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_panel_fits_and_emits_orbit_rings_when_working() {
        use lumo_core::config::{AiAccount, AiAuthKind, AiProvider};
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let gfx = lumo_compose::Gfx::new().unwrap();
        let ctx = Ctx { apps: 6, monitor: 0, w: 1366.0, h: 768.0 };
        let mut st = State::new(Default::default(), look);
        st.cfg.ai.connections.push(AiAccount {
            id: "ai:ag".into(),
            provider: AiProvider::Antigravity,
            label: "Antigravity".into(),
            handle: "ada@studio.dev".into(),
            auth: AiAuthKind::LocalAuto,
            endpoint: String::new(),
            enabled: true,
        });
        st.ai_accounts_status.push(AccountStatus {
            account_id: "ai:ag".into(),
            provider: AiProvider::Antigravity,
            label: "Antigravity".into(),
            handle: "ada@studio.dev".into(),
            installed: true,
            running: true,
            working: true,
            active_count: 1,
            plan: None,
            error: None,
        });
        st.ai_any_working = true;
        let (w, h) = size(&st, ctx);
        assert!(w <= ctx.w && h <= ctx.h);
        gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, w, h), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                assert!(ui.out.sprites.iter().any(|s| matches!(s.draw, Drawn::AiDots { active: true, .. })));
                let (br, bh) = ui.out.body.expect("body");
                p.inner(rect(br.x, br.y, br.w, bh), |p| {
                    let mut bui = Ui::new(p, &st, ctx);
                    body(&mut bui);
                    assert!(bui.out.sprites.iter().any(|s| matches!(s.draw, Drawn::AiOrbit { active: true, .. })));
                });
            })
        })
        .unwrap();
    }
}
