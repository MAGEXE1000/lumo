//! Unified Connected Accounts Hub (`What::Accounts`): one smooth multi-account manager
//! across AI (`Antigravity`, `Claude`, `Codex`, `Copilot`, `Gemini`, `Cursor`, `T3 Code`),
//! Passwords (`Bitwarden`, `Proton Pass`), and Mail (`Gmail`, `Outlook`, `iCloud`, `Yahoo`,
//! `Fastmail`, `Custom`), with original multi-color brand marks and inline connect flows.
use super::ai::{auth_label, fit_line};
use crate::state::*;
use crate::ui::*;
use lumo_compose::Align;
use lumo_core::config::{AiAuthKind, AiProvider, VaultAuthKind, VaultProvider};
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use lumo_platform::mail::Provider as MailProvider;

const W: f32 = 660.0;
const H: f32 = 574.0;
const PAD: f32 = 18.0;

pub fn size(_st: &State, ctx: Ctx) -> (f32, f32) {
    (W.min(ctx.w - 24.0), H.min(ctx.h - 60.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    // Header: Connected accounts title + compact 3-tab segmented switcher (AI / Passwords / Mail).
    let mut head = a.cut_top(38.0);
    ui.section_break(a.y + 7.0);
    a.cut_top(14.0);

    let tabs: Vec<(String, bool, Act)> = vec![
        (tr("AI").to_string(), st.accounts_tab == AccountsTab::Ai, Act::OpenAccounts(AccountsTab::Ai)),
        (tr("Passwords").to_string(), st.accounts_tab == AccountsTab::Passwords, Act::OpenAccounts(AccountsTab::Passwords)),
        (tr("Mail").to_string(), st.accounts_tab == AccountsTab::Mail, Act::OpenAccounts(AccountsTab::Mail)),
    ];
    let seg_w = tabs
        .iter()
        .map(|(l, _, _)| ui.p.measure(l, 12.5, 600).ceil() + 28.0)
        .fold(0.0_f32, f32::max)
        * tabs.len() as f32;
    let seg_r = head.cut_right(seg_w.clamp(240.0, 320.0)).center(seg_w.clamp(240.0, 320.0), 34.0);
    ui.segments(seg_r, &tabs);
    head.cut_right(12.0);

    if st.can_go_back() {
        let back = head.cut_left(32.0).center(30.0, 30.0);
        ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
        ui.p.icon(g::LEFT, back, 15.0, c.text);
        ui.spot(back, tr("Back"), 15.0, Act::PanelBack).tip = Some(tr("Back").into());
        head.cut_left(8.0);
    }

    let badge = head.cut_left(32.0).center(32.0, 32.0);
    ui.p.fill(badge, 10.0, c.accent.alpha(if c.dark { 0.20 } else { 0.14 }));
    ui.p.icon(g::USER_PLUS, badge, 16.5, c.accent);
    head.cut_left(10.0);
    ui.enter_heading("acc:hdr:title", tr("Connected accounts"), head, 18.0, 800, c.text, Align::Left);

    // Tab body area (scrollable so large multi-account lists + inline connect drawers always fit!).
    let total_h = body_height(st).max(a.h);
    ui.out.body = Some((a, total_h));
}

fn body_height(st: &State) -> f32 {
    match st.accounts_tab {
        AccountsTab::Ai => {
            let n = st.cfg.ai.connections.len();
            let list_h = if n == 0 { 66.0 } else { n as f32 * 64.0 };
            let df_h = if st.ai_device_flow.is_some() { 112.0 } else { 0.0 };
            let form_h = if st.ai_connect.is_some() { 216.0 } else { 0.0 };
            24.0 + list_h + 16.0 + df_h + form_h + 24.0 + 2.0 * 74.0 + 20.0
        }
        AccountsTab::Passwords => {
            let n = st.cfg.vault.accounts.len();
            let list_h = if n == 0 { 66.0 } else { n as f32 * 64.0 };
            let form_h = if st.vault.adding.is_some() { 238.0 } else { 0.0 };
            24.0 + list_h + 16.0 + form_h + 24.0 + 96.0 + 20.0
        }
        AccountsTab::Mail => {
            let n = st.mail_accounts().len();
            let list_h = if n == 0 { 66.0 } else { n as f32 * 64.0 };
            24.0 + list_h + 16.0 + 24.0 + 2.0 * 74.0 + 20.0
        }
    }
}

pub fn body(ui: &mut Ui) {
    match ui.st.accounts_tab {
        AccountsTab::Ai => draw_ai_tab(ui),
        AccountsTab::Passwords => draw_passwords_tab(ui),
        AccountsTab::Mail => draw_mail_tab(ui),
    }
}

fn section_head(ui: &mut Ui, a: &mut Rect, title: &str, right_pill: Option<(&str, Act)>) {
    let c = ui.c;
    let mut row = a.cut_top(24.0);
    a.cut_top(6.0);
    if let Some((lbl, act)) = right_pill {
        let w = ui.p.measure(lbl, 11.2, 700).ceil() + 20.0;
        let b = row.cut_right(w).center(w, 22.0);
        ui.p.fill(b, 11.0, c.card);
        ui.center(lbl, b, 11.2, 700, c.accent);
        ui.spot(b, lbl, 11.0, act);
        row.cut_right(8.0);
    }
    ui.text(title, row, 12.2, 700, c.dim);
}

fn draw_ai_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();

    section_head(
        ui,
        &mut a,
        tr("Connected AI accounts"),
        Some((if st.cfg.ai.show_island { tr("AI island: On") } else { tr("AI island: Off") }, Act::ToggleAiIsland)),
    );

    if st.cfg.ai.connections.is_empty() {
        let card = a.cut_top(58.0);
        a.cut_top(14.0);
        ui.card(card);
        ui.center(tr("No AI accounts connected yet — pick a provider below"), card, 12.5, 500, c.dim);
    } else {
        for acc in &st.cfg.ai.connections {
            let slot = a.cut_top(64.0);
            let card = rect(slot.x, slot.y, slot.w, 56.0);
            let brand = brand_for_ai(acc.provider);
            let b_col = brand_color(brand);
            let live = st.ai_accounts_status.iter().find(|s| s.account_id == acc.id);
            let working = live.is_some_and(|s| s.working);

            ui.p.fill(card, 14.0, c.card);
            ui.p.stroke(card, 14.0, 1.0, if working { b_col.alpha(0.6) } else { c.line.alpha(0.5) });
            let mut r = card.inset(12.0, 8.0);

            let icon_r = r.cut_left(36.0).center(36.0, 36.0);
            if working {
                ui.ai_orbit_ring(format!("acc:ai:orb:{}", acc.id), icon_r, b_col, true);
                if brand == Brand::Copilot {
                    draw_brand(ui.p, icon_r.center(20.0, 20.0), brand);
                } else {
                    draw_app_brand(ui.p, st, icon_r.center(20.0, 20.0), brand);
                }
            } else {
                ui.p.fill(icon_r, 10.0, b_col.alpha(if c.dark { 0.16 } else { 0.11 }));
                if brand == Brand::Copilot {
                    draw_brand(ui.p, icon_r.center(22.0, 22.0), brand);
                } else {
                    draw_app_brand(ui.p, st, icon_r.center(22.0, 22.0), brand);
                }
            }
            r.cut_left(12.0);

            // Right: Remove + Toggle switch.
            let rem_r = r.cut_right(28.0).center(26.0, 26.0);
            ui.p.circle(rem_r.cx(), rem_r.cy(), 13.0, c.well);
            ui.p.icon(g::DELETE, rem_r, 13.0, c.dim);
            ui.spot(rem_r, tr("Remove"), 13.0, Act::AiRemoveAccount(acc.id.clone())).tip = Some(tr("Remove").into());
            r.cut_right(8.0);

            let tog_r = r.cut_right(44.0).center(42.0, 24.0);
            ui.p.toggle_switch(tog_r, acc.enabled, &c, true);
            ui.spot(tog_r, &acc.label, 12.0, Act::AiToggleAccount(acc.id.clone())).role = Role::Toggle(acc.enabled);
            r.cut_right(10.0);

            // Status pill.
            let (status_s, status_c) = if working {
                (tr("Working"), b_col)
            } else if acc.enabled {
                (tr("Connected"), c.good)
            } else {
                (tr("Off"), c.faint)
            };
            let sw = ui.p.measure(status_s, 11.0, 700).ceil() + 18.0;
            let sp = r.cut_right(sw).center(sw, 22.0);
            ui.p.fill(sp, 11.0, status_c.alpha(if c.dark { 0.18 } else { 0.12 }));
            ui.center(status_s, sp, 11.0, 700, status_c);
            r.cut_right(10.0);

            let title = if acc.label.trim().is_empty() { acc.provider.display_name() } else { acc.label.as_str() };
            ui.text(&fit_line(ui, title, r.w, 13.6, 700), rect(r.x, r.y + 2.0, r.w, 19.0), 13.6, 700, c.text);
            let sub = if !acc.handle.is_empty() {
                format!("{} · {}", acc.provider.display_name(), acc.handle)
            } else {
                format!("{} · {}", acc.provider.display_name(), auth_label(acc.auth))
            };
            ui.text(&fit_line(ui, &sub, r.w, 11.4, 500), rect(r.x, r.y + 21.0, r.w, 16.0), 11.4, 500, c.dim);
        }
        ui.section_break(a.y + 5.0);
        a.cut_top(10.0);
    }

    // Active GitHub Copilot Device Flow card.
    if let Some(df) = &st.ai_device_flow {
        let box_r = a.cut_top(102.0);
        a.cut_top(10.0);
        let col = brand_color(Brand::Copilot);
        ui.p.fill(box_r, 15.0, col.alpha(if c.dark { 0.14 } else { 0.10 }));
        ui.p.stroke(box_r, 15.0, 1.3, col.alpha(0.65));
        let mut bi = box_r.inset(14.0, 10.0);
        let mut top = bi.cut_top(22.0);
        let cw = ui.p.measure(tr("Cancel"), 11.0, 600).ceil() + 18.0;
        let cb = top.cut_right(cw).center(cw, 22.0);
        ui.p.fill(cb, 11.0, c.track);
        ui.center(tr("Cancel"), cb, 11.0, 600, c.dim);
        ui.spot(cb, tr("Cancel"), 11.0, Act::AiCancelDeviceFlow);
        draw_brand(ui.p, top.cut_left(18.0).center(16.0, 16.0), Brand::Copilot);
        top.cut_left(8.0);
        ui.text("GitHub Copilot Device Sign-in", top, 13.0, 700, c.text);
        bi.cut_top(6.0);
        let mut mid = bi.cut_top(32.0);
        let cpw = ui.p.measure(tr("Copy"), 11.5, 700).ceil() + 26.0;
        let cpb = mid.cut_right(cpw).center(cpw, 28.0);
        ui.p.fill(cpb, 14.0, c.accent);
        ui.center(tr("Copy"), cpb, 11.5, 700, c.on_accent);
        ui.spot(cpb, tr("Copy"), 14.0, Act::Copy(df.user_code.clone()));
        mid.cut_right(8.0);
        ui.p.fill(mid, 10.0, c.well);
        ui.center(&df.user_code, mid, 16.0, 800, c.text);
        bi.cut_top(5.0);
        ui.text(&fit_line(ui, &df.status_msg, bi.w, 11.2, 500), bi, 11.2, 500, c.dim);
    }

    // Inline Add AI Account form drawer when a provider tile was clicked.
    if let Some(draft) = &st.ai_connect {
        let form = a.cut_top(204.0);
        a.cut_top(12.0);
        draw_ai_connect_form(ui, form, draft);
    }

    section_head(ui, &mut a, tr("Add AI account"), None);
    let providers = [
        AiProvider::Antigravity,
        AiProvider::Claude,
        AiProvider::Codex,
        AiProvider::Copilot,
        AiProvider::Gemini,
        AiProvider::Cursor,
        AiProvider::T3Code,
        AiProvider::Custom,
    ];
    for chunk in providers.chunks(4) {
        let row = a.cut_top(66.0);
        a.cut_top(8.0);
        for (&prov, cell) in chunk.iter().zip(row.columns(4, 8.0)) {
            let brand = brand_for_ai(prov);
            let b_col = brand_color(brand);
            let selected = st.ai_connect.as_ref().is_some_and(|d| d.provider == prov);
            ui.p.fill(cell, 14.0, c.card);
            ui.p.stroke(cell, 14.0, if selected { 1.6 } else { 1.0 }, if selected { c.accent } else { c.line.alpha(0.5) });
            let badge = rect(cell.cx() - 15.0, cell.y + 8.0, 30.0, 30.0);
            ui.p.fill(badge, 9.0, b_col.alpha(if c.dark { 0.16 } else { 0.11 }));
            if brand == Brand::Copilot {
                draw_brand(ui.p, badge.center(20.0, 20.0), brand);
            } else {
                draw_app_brand(ui.p, st, badge.center(20.0, 20.0), brand);
            }
            ui.center(prov.display_name(), rect(cell.x + 4.0, cell.bottom() - 22.0, cell.w - 8.0, 18.0), 11.8, 700, c.text);
            ui.spot(cell, prov.display_name(), 14.0, Act::AiConnectStart(prov));
        }
    }
}

fn draw_ai_connect_form(ui: &mut Ui, r: Rect, draft: &AiConnectDraft) {
    let c = ui.c;
    let brand = brand_for_ai(draft.provider);
    let b_col = brand_color(brand);
    ui.p.fill(r, 16.0, c.card);
    ui.p.stroke(r, 16.0, 1.3, b_col.alpha(0.55));
    let mut inner = r.inset(14.0, 12.0);

    let mut top = inner.cut_top(26.0);
    let cw = ui.p.measure(tr("Cancel"), 11.2, 600).ceil() + 18.0;
    let cb = top.cut_right(cw).center(cw, 24.0);
    ui.p.fill(cb, 12.0, c.track);
    ui.center(tr("Cancel"), cb, 11.2, 600, c.dim);
    ui.spot(cb, tr("Cancel"), 12.0, Act::AiConnectCancel);

    draw_brand(ui.p, top.cut_left(22.0).center(18.0, 18.0), brand);
    top.cut_left(8.0);
    ui.text(&format!("{} {}", tr("Connect"), draft.provider.display_name()), top, 14.0, 700, c.text);
    inner.cut_top(8.0);

    // Auth mode segmented tabs (GPU sliding `TabPill` + `tab_spot`).
    let auth_modes: &[AiAuthKind] = match draft.provider {
        AiProvider::Copilot => &[AiAuthKind::GitHubDevice, AiAuthKind::OAuthToken],
        AiProvider::Custom => &[AiAuthKind::CustomUrl, AiAuthKind::ApiKey],
        _ => &[AiAuthKind::LocalAuto, AiAuthKind::ApiKey, AiAuthKind::OAuthToken],
    };
    let mode_items: Vec<(String, bool, Act)> = auth_modes
        .iter()
        .map(|&m| (auth_label(m).to_string(), draft.auth == m, Act::AiConnectAuth(m)))
        .collect();
    let mode_w = mode_items
        .iter()
        .map(|(l, _, _)| ui.p.measure(l, 11.4, 700).ceil() + 24.0)
        .fold(0.0_f32, f32::max)
        * mode_items.len() as f32;
    let mode_row = inner.cut_top(28.0);
    ui.segments(rect(mode_row.x, mode_row.y, mode_w.min(mode_row.w), mode_row.h), &mode_items);
    inner.cut_top(8.0);

    // Label + Handle row.
    let row1 = inner.cut_top(36.0).columns(2, 8.0);
    ui.field(row1[0], Field::AiLabel, tr("Account label (e.g. Work)"), None, 12.5);
    ui.field(row1[1], Field::AiHandle, tr("Email or handle"), None, 12.5);
    inner.cut_top(8.0);

    // Secret / Endpoint row or 1-click Copilot Device Flow CTA.
    if draft.auth == AiAuthKind::GitHubDevice {
        let btn = inner.cut_top(36.0);
        ui.p.fill(btn, 18.0, c.accent);
        ui.center(tr("Sign in with GitHub"), btn, 13.0, 700, c.on_accent);
        ui.spot(btn, tr("Sign in with GitHub"), 18.0, Act::AiConnectCopilotDevice);
    } else {
        if matches!(draft.auth, AiAuthKind::ApiKey | AiAuthKind::OAuthToken) {
            ui.field(inner.cut_top(36.0), Field::AiSecret, tr("API key or token (saved in Windows vault)"), Some(g::KEY_ICON), 12.5);
            inner.cut_top(8.0);
        } else if draft.auth == AiAuthKind::CustomUrl {
            ui.field(inner.cut_top(36.0), Field::AiEndpoint, "https://… or C:\\…\\limits.json", Some(g::GLOBE), 12.5);
            inner.cut_top(8.0);
        }
        let mut foot = inner.cut_top(34.0);
        let save_w = (ui.p.measure(tr("Save account"), 12.5, 700).ceil() + 30.0).max(118.0);
        let sb = foot.cut_right(save_w).center(save_w, 32.0);
        ui.p.fill(sb, 16.0, c.accent);
        ui.center(tr("Save account"), sb, 12.5, 700, c.on_accent);
        ui.spot(sb, tr("Save account"), 16.0, Act::AiConnectSubmit);
        if let Some(err) = &draft.error {
            ui.text(&fit_line(ui, err, foot.w - 8.0, 11.2, 600), foot, 11.2, 600, c.bad);
        }
    }
}

fn draw_passwords_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();

    section_head(ui, &mut a, tr("Connected password vaults"), Some((tr("Open vault"), Act::OpenVault)));

    if st.cfg.vault.accounts.is_empty() {
        let card = a.cut_top(58.0);
        a.cut_top(14.0);
        ui.card(card);
        ui.center(tr("No vaults connected yet — add Bitwarden or Proton Pass below"), card, 12.5, 500, c.dim);
    } else {
        for acc in &st.cfg.vault.accounts {
            let slot = a.cut_top(64.0);
            let card = rect(slot.x, slot.y, slot.w, 56.0);
            let brand = brand_for_vault(acc.provider);
            let b_col = brand_color(brand);
            ui.p.fill(card, 14.0, c.card);
            ui.p.stroke(card, 14.0, 1.0, c.line.alpha(0.5));
            let mut r = card.inset(12.0, 8.0);

            let icon_r = r.cut_left(36.0).center(36.0, 36.0);
            ui.p.fill(icon_r, 10.0, b_col.alpha(if c.dark { 0.16 } else { 0.11 }));
            draw_app_brand(ui.p, st, icon_r.center(22.0, 22.0), brand);
            r.cut_left(12.0);

            let rem_r = r.cut_right(28.0).center(26.0, 26.0);
            ui.p.circle(rem_r.cx(), rem_r.cy(), 13.0, c.well);
            ui.p.icon(g::DELETE, rem_r, 13.0, c.dim);
            ui.spot(rem_r, tr("Remove"), 13.0, Act::VaultRemoveAccount(acc.id.clone())).tip = Some(tr("Remove").into());
            r.cut_right(8.0);

            let status_s = if st.vault.unlocked { tr("Unlocked") } else { tr("Locked") };
            let status_c = if st.vault.unlocked { c.good } else { c.dim };
            let sw = ui.p.measure(status_s, 11.0, 700).ceil() + 18.0;
            let sp = r.cut_right(sw).center(sw, 22.0);
            ui.p.fill(sp, 11.0, status_c.alpha(if c.dark { 0.18 } else { 0.12 }));
            ui.center(status_s, sp, 11.0, 700, status_c);
            r.cut_right(10.0);

            let title = if acc.label.trim().is_empty() { acc.provider.display_name() } else { acc.label.as_str() };
            ui.text(&fit_line(ui, title, r.w, 13.6, 700), rect(r.x, r.y + 2.0, r.w, 19.0), 13.6, 700, c.text);
            let sub = if !acc.email.is_empty() {
                format!("{} · {}", acc.provider.display_name(), acc.email)
            } else {
                acc.provider.display_name().to_string()
            };
            ui.text(&fit_line(ui, &sub, r.w, 11.4, 500), rect(r.x, r.y + 21.0, r.w, 16.0), 11.4, 500, c.dim);
        }
        ui.section_break(a.y + 5.0);
        a.cut_top(10.0);
    }

    if let Some(prov) = st.vault.adding {
        let form = a.cut_top(226.0);
        a.cut_top(12.0);
        draw_vault_connect_form(ui, form, prov);
    }

    section_head(ui, &mut a, tr("Add password vault"), None);
    let row = a.cut_top(88.0).columns(2, 10.0);
    for (prov, sub, cell) in [
        (VaultProvider::Bitwarden, tr("Official US/EU & self-hosted Vaultwarden"), row[0]),
        (VaultProvider::ProtonPass, tr("Official pass-cli or DPAPI encrypted export"), row[1]),
    ] {
        let brand = brand_for_vault(prov);
        let b_col = brand_color(brand);
        let on = st.vault.adding == Some(prov);
        ui.p.fill(cell, 15.0, c.card);
        ui.p.stroke(cell, 15.0, if on { 1.6 } else { 1.0 }, if on { c.accent } else { c.line.alpha(0.55) });
        let mut ci = cell.inset(14.0, 14.0);
        let icon_r = ci.cut_left(40.0).center(40.0, 40.0);
        ui.p.fill(icon_r, 12.0, b_col.alpha(if c.dark { 0.18 } else { 0.12 }));
        draw_app_brand(ui.p, st, icon_r.center(24.0, 24.0), brand);
        ci.cut_left(12.0);
        ui.text(prov.display_name(), rect(ci.x, ci.y + 4.0, ci.w, 20.0), 14.2, 700, c.text);
        ui.text(&fit_line(ui, sub, ci.w, 11.4, 500), rect(ci.x, ci.y + 26.0, ci.w, 16.0), 11.4, 500, c.dim);
        ui.spot(cell, prov.display_name(), 15.0, Act::VaultAddStart(prov));
    }
}

fn draw_vault_connect_form(ui: &mut Ui, r: Rect, prov: VaultProvider) {
    let (st, c) = (ui.st, ui.c);
    let brand = brand_for_vault(prov);
    let b_col = brand_color(brand);
    ui.p.fill(r, 16.0, c.card);
    ui.p.stroke(r, 16.0, 1.3, b_col.alpha(0.55));
    let mut inner = r.inset(14.0, 12.0);

    let mut top = inner.cut_top(26.0);
    let cw = ui.p.measure(tr("Cancel"), 11.2, 600).ceil() + 18.0;
    let cb = top.cut_right(cw).center(cw, 24.0);
    ui.p.fill(cb, 12.0, c.track);
    ui.center(tr("Cancel"), cb, 11.2, 600, c.dim);
    ui.spot(cb, tr("Cancel"), 12.0, Act::VaultAddCancel);
    draw_brand(ui.p, top.cut_left(22.0).center(18.0, 18.0), brand);
    top.cut_left(8.0);
    ui.text(&format!("{} {}", tr("Connect"), prov.display_name()), top, 14.0, 700, c.text);
    inner.cut_top(8.0);

    match prov {
        VaultProvider::Bitwarden => {
            let mode_items = [
                (tr("Email & password").to_string(), st.vault.add_auth == VaultAuthKind::BitwardenPassword, Act::VaultAddAuth(VaultAuthKind::BitwardenPassword)),
                (tr("API key").to_string(), st.vault.add_auth == VaultAuthKind::BitwardenApiKey, Act::VaultAddAuth(VaultAuthKind::BitwardenApiKey)),
            ];
            let mr = inner.cut_top(28.0);
            let mw = mode_items
                .iter()
                .map(|(l, _, _)| ui.p.measure(l, 11.4, 700).ceil() + 24.0)
                .fold(0.0_f32, f32::max)
                * mode_items.len() as f32;
            ui.segments(rect(mr.x, mr.y, mw.min(mr.w), mr.h), &mode_items);
            inner.cut_top(8.0);
            let r1 = inner.cut_top(34.0).columns(2, 8.0);
            ui.field(r1[0], Field::VaultLabel, tr("Account label"), None, 12.2);
            ui.field(r1[1], Field::VaultServer, "https://vault.bitwarden.com", Some(g::GLOBE), 12.2);
            inner.cut_top(6.0);
            let r2 = inner.cut_top(34.0).columns(2, 8.0);
            ui.field(r2[0], Field::VaultEmail, tr("Email address"), Some(g::MAIL), 12.2);
            ui.field(r2[1], Field::VaultPassword, tr("Master password"), Some(g::KEY_ICON), 12.2);
            inner.cut_top(6.0);
            if st.vault.add_auth == VaultAuthKind::BitwardenApiKey {
                let r3 = inner.cut_top(34.0).columns(2, 8.0);
                ui.field(r3[0], Field::VaultApiClient, "client_id", None, 12.0);
                ui.field(r3[1], Field::VaultApiSecret, "client_secret", Some(g::KEY_ICON), 12.0);
                inner.cut_top(6.0);
            }
            let mut foot = inner.cut_top(34.0);
            let bw = (ui.p.measure(tr("Connect & sync"), 12.5, 700).ceil() + 28.0).max(126.0);
            let sb = foot.cut_right(bw).center(bw, 32.0);
            ui.p.fill(sb, 16.0, c.accent);
            ui.center(tr("Connect & sync"), sb, 12.5, 700, c.on_accent);
            ui.spot(sb, tr("Connect & sync"), 16.0, Act::VaultConnectBitwarden);
            if let Some(err) = &st.vault.error {
                ui.text(&fit_line(ui, err, foot.w - 8.0, 11.2, 600), foot, 11.2, 600, c.bad);
            }
        }
        VaultProvider::ProtonPass => {
            let r1 = inner.cut_top(34.0).columns(2, 8.0);
            ui.field(r1[0], Field::VaultLabel, tr("Account label"), None, 12.2);
            ui.field(r1[1], Field::VaultEmail, tr("Proton email (optional)"), Some(g::MAIL), 12.2);
            inner.cut_top(10.0);
            let btns = inner.cut_top(36.0).columns(2, 8.0);
            ui.p.fill(btns[0], 18.0, c.accent);
            let cli_lbl = if st.vault.proton_cli_available { tr("Connect pass-cli") } else { tr("Launch pass-cli login") };
            ui.center(cli_lbl, btns[0], 12.2, 700, c.on_accent);
            ui.spot(btns[0], cli_lbl, 18.0, if st.vault.proton_cli_available { Act::VaultConnectProtonCli } else { Act::VaultLaunchProtonLogin });

            ui.p.fill(btns[1], 18.0, c.track);
            ui.center(tr("Import .json export"), btns[1], 12.2, 700, c.text);
            ui.spot(btns[1], tr("Import .json export"), 18.0, Act::VaultImportProtonJson);
            inner.cut_top(8.0);
            if let Some(err) = &st.vault.error {
                ui.text(&fit_line(ui, err, inner.w, 11.2, 600), inner.cut_top(18.0), 11.2, 600, c.bad);
            } else {
                ui.text(
                    &fit_line(ui, tr("Exports are encrypted with Windows DPAPI on this PC"), inner.w, 11.2, 500),
                    inner.cut_top(18.0),
                    11.2,
                    500,
                    c.dim,
                );
            }
        }
    }
}

fn brand_for_mail_provider(p: MailProvider) -> Brand {
    match p {
        MailProvider::Gmail => Brand::Gmail,
        MailProvider::Outlook => Brand::Outlook,
        MailProvider::ICloud => Brand::ICloud,
        MailProvider::Yahoo => Brand::Yahoo,
        MailProvider::Fastmail => Brand::Fastmail,
        MailProvider::Proton => Brand::ProtonMail,
        MailProvider::Custom => Brand::Custom,
    }
}

fn draw_mail_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let accounts = st.mail_accounts();

    section_head(ui, &mut a, tr("Connected mailboxes"), Some((tr("Open mail"), Act::Open(What::Mail))));

    if accounts.is_empty() {
        let card = a.cut_top(58.0);
        a.cut_top(14.0);
        ui.card(card);
        ui.center(tr("No mailboxes connected yet — add one below"), card, 12.5, 500, c.dim);
    } else {
        for acc in &accounts {
            let slot = a.cut_top(64.0);
            let card = rect(slot.x, slot.y, slot.w, 56.0);
            let prov = lumo_platform::mail::detect_provider(&acc.email).provider;
            let brand = brand_for_mail_provider(prov);
            let b_col = brand_color(brand);
            ui.p.fill(card, 14.0, c.card);
            ui.p.stroke(card, 14.0, 1.0, c.line.alpha(0.5));
            let mut r = card.inset(12.0, 8.0);

            let icon_r = r.cut_left(36.0).center(36.0, 36.0);
            ui.p.fill(icon_r, 10.0, b_col.alpha(if c.dark { 0.16 } else { 0.11 }));
            draw_brand(ui.p, icon_r.center(22.0, 22.0), brand);
            r.cut_left(12.0);

            let rem_r = r.cut_right(28.0).center(26.0, 26.0);
            ui.p.circle(rem_r.cx(), rem_r.cy(), 13.0, c.well);
            ui.p.icon(g::DELETE, rem_r, 13.0, c.dim);
            ui.spot(rem_r, tr("Remove"), 13.0, Act::MailRemoveAccount(acc.email.clone())).tip = Some(tr("Remove").into());
            r.cut_right(10.0);

            let title = st.mail_account_label(&acc.email);
            ui.text(&fit_line(ui, &title, r.w, 13.6, 700), rect(r.x, r.y + 2.0, r.w, 19.0), 13.6, 700, c.text);
            ui.text(&fit_line(ui, &acc.email, r.w, 11.4, 500), rect(r.x, r.y + 21.0, r.w, 16.0), 11.4, 500, c.dim);
        }
        ui.section_break(a.y + 5.0);
        a.cut_top(10.0);
    }

    section_head(ui, &mut a, tr("Add mailbox"), None);
    let providers = [
        (MailProvider::Gmail, "Gmail", Brand::Gmail),
        (MailProvider::Outlook, "Outlook", Brand::Outlook),
        (MailProvider::ICloud, "iCloud", Brand::ICloud),
        (MailProvider::Proton, "Proton Mail", Brand::ProtonMail),
        (MailProvider::Yahoo, "Yahoo", Brand::Yahoo),
        (MailProvider::Fastmail, "Fastmail", Brand::Fastmail),
        (MailProvider::Custom, "IMAP", Brand::Custom),
    ];
    for chunk in providers.chunks(4) {
        let row = a.cut_top(66.0);
        a.cut_top(8.0);
        for (&(prov, lbl, brand), cell) in chunk.iter().zip(row.columns(4, 8.0)) {
            let b_col = brand_color(brand);
            ui.p.fill(cell, 14.0, c.card);
            ui.p.stroke(cell, 14.0, 1.0, c.line.alpha(0.5));
            let badge = rect(cell.cx() - 15.0, cell.y + 8.0, 30.0, 30.0);
            ui.p.fill(badge, 9.0, b_col.alpha(if c.dark { 0.16 } else { 0.11 }));
            draw_brand(ui.p, badge.center(20.0, 20.0), brand);
            ui.center(lbl, rect(cell.x + 4.0, cell.bottom() - 22.0, cell.w - 8.0, 18.0), 11.8, 700, c.text);
            ui.spot(cell, lbl, 14.0, if prov == MailProvider::Proton { Act::MailProvider(MailProvider::Proton) } else { Act::MailAddAccount });
        }
    }
    let bridge_txt = if st.proton_bridge_detected {
        tr("Proton Mail Bridge detected (127.0.0.1:1143)")
    } else {
        tr("Proton Mail uses local Bridge (127.0.0.1:1143)")
    };
    ui.text(&fit_line(ui, bridge_txt, a.w, 11.2, 500), a.cut_top(18.0), 11.2, 500, if st.proton_bridge_detected { c.good } else { c.dim });
}
