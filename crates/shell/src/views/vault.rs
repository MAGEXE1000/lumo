//! Native Bitwarden & Proton Pass Password Vault (`What::Vault`):
//! multi-account filter pills with authentic original brand marks, native Bitwarden unlock + 2FA,
//! Proton Pass CLI & DPAPI encrypted export, instant search, live RFC 6238 TOTP countdown chips,
//! and history-excluded auto-clearing password copy.
use super::ai::fit_line;
use crate::state::*;
use crate::ui::*;
use lumo_compose::{Align, TextStyle};
use lumo_core::color::Color;
use lumo_core::config::{VaultAccount, VaultProvider};
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use lumo_platform::vault::{compute_totp, now_unix_secs, VaultItem};

const W: f32 = 436.0;
const PAD: f32 = 16.0;
const HEAD_H: f32 = 36.0;
const ROW_H: f32 = 66.0;
const ROW_GAP: f32 = 8.0;

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let h = if st.cfg.vault.accounts.is_empty() {
        312.0
    } else if !st.vault.unlocked {
        let extra = if st.vault.two_factor_account.is_some() { 54.0 } else { 0.0 }
            + if st.vault.error.is_some() { 38.0 } else { 0.0 };
        (408.0_f32 + extra).min(530.0)
    } else {
        532.0
    };
    (W.min(ctx.w - 24.0), h.min(ctx.h - 48.0))
}

fn brand_for_os_vault(p: lumo_platform::vault::VaultProvider) -> Brand {
    match p {
        lumo_platform::vault::VaultProvider::Bitwarden => Brand::Bitwarden,
        lumo_platform::vault::VaultProvider::ProtonPass => Brand::ProtonPass,
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    // Header: optional `<` Back + Shield-Check badge + bold "Passwords" + Lock (when unlocked) + Sync + "+" (Accounts).
    let mut head = a.cut_top(HEAD_H);
    a.cut_top(10.0);

    if st.can_go_back() {
        let back = head.cut_left(32.0).center(30.0, 30.0);
        ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
        ui.p.icon(g::LEFT, back, 15.0, c.text);
        ui.spot(back, tr("Back"), 15.0, Act::PanelBack).tip = Some(tr("Back").into());
        head.cut_left(8.0);
    }

    let badge = head.cut_left(32.0).center(32.0, 32.0);
    ui.p.fill(badge, 10.0, c.accent.alpha(if c.dark { 0.20 } else { 0.14 }));
    ui.p.icon(g::SHIELD_CHECK, badge, 17.5, c.accent);
    head.cut_left(10.0);

    let add_r = head.cut_right(30.0).center(30.0, 30.0);
    ui.p.circle(add_r.cx(), add_r.cy(), 15.0, c.card);
    ui.p.icon(g::PLUS, add_r, 15.5, c.text);
    ui.spot(add_r, tr("Accounts"), 15.0, Act::OpenAccounts(AccountsTab::Passwords))
        .tip = Some(tr("Manage accounts").into());
    head.cut_right(6.0);

    if st.vault.unlocked {
        let sync_r = head.cut_right(30.0).center(30.0, 30.0);
        ui.p.circle(sync_r.cx(), sync_r.cy(), 15.0, c.card);
        ui.p.icon(g::REFRESH, sync_r, 14.5, if st.vault.syncing { c.accent } else { c.text });
        ui.spot(sync_r, tr("Refresh"), 15.0, Act::VaultSyncAll).tip = Some(tr("Refresh").into());
        head.cut_right(6.0);

        let lock_r = head.cut_right(30.0).center(30.0, 30.0);
        ui.p.circle(lock_r.cx(), lock_r.cy(), 15.0, c.card);
        ui.p.icon(g::LOCK, lock_r, 14.5, c.text);
        ui.spot(lock_r, tr("Lock"), 15.0, Act::VaultLock).tip = Some(tr("Lock").into());
        head.cut_right(8.0);
    }

    ui.enter_heading("vault:hdr:title", tr("Passwords"), head, 17.5, 800, c.text, Align::Left);

    if st.cfg.vault.accounts.is_empty() {
        draw_empty_vault(ui, a);
        return;
    }

    // Multi-account proportional filter pills (`All` + each Bitwarden / Proton Pass account with original icon).
    draw_account_pills(ui, &mut a);
    ui.section_break(a.y - 5.0);

    // Feedback banner (copied secret hint or error).
    if let Some((hint, until)) = &st.vault.copied_hint {
        if *until > std::time::Instant::now() {
            let bar = a.cut_top(28.0);
            a.cut_top(8.0);
            ui.p.fill(bar, 10.0, c.good.alpha(if c.dark { 0.18 } else { 0.12 }));
            let mut bi = bar.inset(10.0, 0.0);
            ui.p.icon(g::CHECK, bi.cut_left(14.0), 13.0, c.good);
            bi.cut_left(6.0);
            ui.text(&fit_line(ui, hint, bi.w, 11.8, 700), bi, 11.8, 700, c.good);
        }
    } else if let Some(err) = &st.vault.error {
        let bar = a.cut_top(32.0);
        a.cut_top(8.0);
        ui.p.fill(bar, 10.0, c.bad.alpha(if c.dark { 0.18 } else { 0.12 }));
        ui.text(&fit_line(ui, err, bar.w - 20.0, 11.8, 600), bar.inset(10.0, 0.0), 11.8, 600, c.bad);
    }

    if !st.vault.unlocked {
        draw_locked_card(ui, a);
        return;
    }

    // Unlocked state: crisp search bar + scrollable credential rows.
    let search_r = a.cut_top(38.0);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);
    ui.field(search_r, Field::VaultSearch, tr("Search passwords"), Some(g::SEARCH), 13.5);

    if st.vault.syncing {
        let wave = a.cut_top(14.0);
        a.cut_top(6.0);
        ui.wavy_progress("vault:sync:bar", wave, -1.0, c.accent, c.track, true);
    }

    let query = st.draft(Field::VaultSearch);
    let list = st.vault.visible_items(query);
    let total_h = if list.is_empty() {
        a.h
    } else {
        (list.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP + 6.0).max(a.h)
    };
    ui.out.body = Some((a, total_h));
}

fn draw_account_pills(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let row = a.cut_top(28.0);
    a.cut_top(10.0);

    let mut x = row.x;
    let gap = 6.0;
    let all_on = st.vault.active_account.is_none();
    let all_lbl = tr("All");
    let all_w = (ui.p.measure(all_lbl, 11.5, 700).ceil() + 22.0).max(44.0);
    let all_r = rect(x, row.y, all_w, row.h);
    ui.p.fill(all_r, 14.0, if all_on { c.accent } else { c.card });
    ui.center(all_lbl, all_r, 11.5, if all_on { 700 } else { 600 }, if all_on { c.on_accent } else { c.text });
    ui.spot(all_r, all_lbl, 14.0, Act::VaultSelectAccount(None)).role = Role::Radio(all_on);
    x += all_w + gap;

    for acc in &st.cfg.vault.accounts {
        let rem = row.right() - x;
        if rem < 58.0 {
            break;
        }
        let on = st.vault.active_account.as_deref() == Some(acc.id.as_str());
        let lbl = if acc.label.trim().is_empty() { acc.provider.display_name() } else { acc.label.as_str() };
        let brand = brand_for_vault(acc.provider);
        let desired_w = (15.0 + 6.0 + ui.p.measure(lbl, 11.5, 700).ceil() + 18.0).min(rem).min(156.0);
        let pill = rect(x, row.y, desired_w, row.h);
        ui.p.fill(pill, 14.0, if on { c.accent } else { c.card });
        let mut pi = pill.inset(8.0, 0.0);
        draw_brand(ui.p, pi.cut_left(15.0).center(14.0, 14.0), brand);
        pi.cut_left(6.0);
        let fitted = fit_line(ui, lbl, pi.w, 11.5, if on { 700 } else { 600 });
        ui.text(&fitted, pi, 11.5, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
        ui.spot(pill, lbl, 14.0, Act::VaultSelectAccount(Some(acc.id.clone()))).role = Role::Radio(on);
        x += desired_w + gap;
    }
}

fn target_vault_account(st: &State) -> Option<&VaultAccount> {
    if let Some(id) = st.vault.unlock_target.as_deref().or(st.vault.active_account.as_deref()) {
        if let Some(acc) = st.cfg.vault.accounts.iter().find(|a| a.id == id) {
            return Some(acc);
        }
    }
    st.cfg.vault.accounts.first()
}

fn draw_locked_card(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let rad = c.card_radius.clamp(14.0, 18.0);
    ui.p.fill(r, rad, c.card);
    ui.p.stroke(r, rad, 1.0, c.line);

    let Some(acc) = target_vault_account(st) else { return };
    let brand = brand_for_vault(acc.provider);
    let b_col = brand_color(brand);
    let mut inner = r.inset(18.0, 18.0);

    // Centered authentic provider emblem + account identity.
    let emblem = rect(inner.cx() - 26.0, inner.y, 52.0, 52.0);
    ui.p.fill(emblem, 16.0, b_col.alpha(if c.dark { 0.18 } else { 0.12 }));
    draw_app_brand(ui.p, st, emblem.center(30.0, 30.0), brand);
    inner.cut_top(62.0);

    let title = if acc.label.trim().is_empty() { acc.provider.display_name() } else { acc.label.as_str() };
    ui.center(&fit_line(ui, title, inner.w, 15.5, 700), inner.cut_top(22.0), 15.5, 700, c.text);
    if !acc.email.is_empty() {
        ui.center(&fit_line(ui, &acc.email, inner.w, 12.0, 500), inner.cut_top(18.0), 12.0, 500, c.dim);
    }
    inner.cut_top(14.0);

    match acc.provider {
        VaultProvider::Bitwarden => {
            ui.field(inner.cut_top(38.0), Field::VaultPassword, tr("Master password"), Some(g::KEY_ICON), 13.5);
            inner.cut_top(10.0);

            if let Some((tf_id, _)) = &st.vault.two_factor_account {
                ui.field(inner.cut_top(38.0), Field::Vault2FA, tr("Two-factor code"), Some(g::SHIELD_LOCK), 13.5);
                inner.cut_top(10.0);
                let btn_r = inner.cut_top(38.0);
                ui.p.fill(btn_r, 19.0, c.accent);
                ui.center(tr("Verify & unlock"), btn_r, 13.5, 700, c.on_accent);
                ui.spot(btn_r, tr("Verify & unlock"), 19.0, Act::VaultSubmit2FA(tf_id.clone()));
            } else {
                let btn_r = inner.cut_top(38.0);
                ui.p.fill(btn_r, 19.0, c.accent);
                let lbl = if st.vault.syncing { tr("Unlocking…") } else { tr("Unlock") };
                ui.center(lbl, btn_r, 13.5, 700, c.on_accent);
                ui.spot(btn_r, lbl, 19.0, Act::VaultUnlockBitwarden(acc.id.clone()));
            }
        }
        VaultProvider::ProtonPass => {
            let cli_btn = inner.cut_top(38.0);
            ui.p.fill(cli_btn, 19.0, c.accent);
            let cli_lbl = if st.vault.proton_cli_available {
                tr("Sync with Proton Pass CLI")
            } else {
                tr("Sign in with Proton Pass CLI")
            };
            ui.center(cli_lbl, cli_btn, 13.0, 700, c.on_accent);
            let cli_act = if st.vault.proton_cli_available {
                Act::VaultSyncAll
            } else {
                Act::VaultLaunchProtonLogin
            };
            ui.spot(cli_btn, cli_lbl, 19.0, cli_act);
            inner.cut_top(8.0);

            let imp_btn = inner.cut_top(34.0);
            ui.p.fill(imp_btn, 17.0, c.track);
            ui.center(tr("Import encrypted export (.json)"), imp_btn, 12.2, 600, c.text);
            ui.spot(imp_btn, tr("Import encrypted export (.json)"), 17.0, Act::VaultImportProtonJson);
        }
    }

    if inner.h >= 24.0 {
        let foot = inner.cut_bottom(18.0);
        let note = tr("Unlocked in memory only · Auto-locks when idle");
        ui.center(&fit_line(ui, note, foot.w, 10.8, 500), foot, 10.8, 500, c.faint);
    }
}

fn draw_empty_vault(ui: &mut Ui, r: Rect) {
    let c = ui.c;
    let rad = c.card_radius.clamp(14.0, 18.0);
    ui.p.fill(r, rad, c.card);
    ui.p.stroke(r, rad, 1.0, c.line);

    let bw = rect(r.cx() - 40.0, r.y + 24.0, 36.0, 36.0);
    let pp = rect(r.cx() + 4.0, r.y + 24.0, 36.0, 36.0);
    ui.p.fill(bw, 11.0, brand_color(Brand::Bitwarden).alpha(if c.dark { 0.18 } else { 0.12 }));
    draw_brand(ui.p, bw.center(22.0, 22.0), Brand::Bitwarden);
    ui.p.fill(pp, 11.0, brand_color(Brand::ProtonPass).alpha(if c.dark { 0.18 } else { 0.12 }));
    draw_brand(ui.p, pp.center(22.0, 22.0), Brand::ProtonPass);

    ui.center(tr("Connect your password vault"), rect(r.x + 16.0, bw.bottom() + 14.0, r.w - 32.0, 22.0), 15.0, 700, c.text);
    ui.p.text(
        tr("Bitwarden, Vaultwarden, and Proton Pass with live TOTP and auto-clearing copy"),
        rect(r.x + 24.0, bw.bottom() + 38.0, r.w - 48.0, 38.0),
        TextStyle { size: 12.0, weight: 500, align: Align::Center, color: c.dim, wrap: true },
    );

    let btn_lbl = tr("Add vault");
    let btn_w = (ui.p.measure(btn_lbl, 13.0, 700).ceil() + 36.0).clamp(136.0, r.w - 48.0);
    let btn = rect(r.cx() - btn_w * 0.5, r.bottom() - 48.0, btn_w, 34.0);
    ui.p.fill(btn, 17.0, c.accent);
    ui.center(btn_lbl, btn, 13.0, 700, c.on_accent);
    ui.spot(btn, btn_lbl, 17.0, Act::OpenAccounts(AccountsTab::Passwords));
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    if !st.vault.unlocked {
        return;
    }
    let query = st.draft(Field::VaultSearch);
    let list = st.vault.visible_items(query);
    let mut a = ui.p.area();
    if list.is_empty() {
        let title = if query.trim().is_empty() { tr("No logins yet") } else { tr("Nothing found") };
        let sub = if query.trim().is_empty() { tr("Sync your vault to view items") } else { query };
        ui.empty(a, g::KEY_ICON, title, sub);
        return;
    }

    let now_u = now_unix_secs();
    let rad = c.card_radius.clamp(12.0, 15.0);
    for item in list {
        let slot = a.cut_top(ROW_H + ROW_GAP);
        let card = rect(slot.x, slot.y, slot.w, ROW_H);
        draw_vault_row(ui, card, rad, item, now_u);
    }
}

fn draw_vault_row(ui: &mut Ui, card: Rect, rad: f32, item: &VaultItem, now_u: u64) {
    let (st, c) = (ui.st, ui.c);
    let brand = brand_for_os_vault(item.provider);
    let b_col = brand_color(brand);
    let revealed = st.vault.revealed_id.as_deref() == Some(item.id.as_str());

    ui.p.fill(card, rad, c.card);
    ui.p.stroke(card, rad, 1.0, c.line.alpha(if c.dark { 0.45 } else { 0.65 }));

    // Primary card click copies password cleanly; nested buttons emitted AFTER win `.rposition`!
    ui.spot(card, &item.name, rad, Act::VaultCopyPassword(item.id.clone()))
        .tip = Some(tr("Copy password").into());

    let mut r = card.inset(10.0, 9.0);

    // Left emblem: crisp initial tile + provider micro-badge in bottom-right corner.
    let emblem = r.cut_left(38.0).center(38.0, 38.0);
    ui.p.fill(emblem, 11.0, c.well);
    let initial = item.name.chars().next().unwrap_or('?').to_uppercase().to_string();
    ui.center(&initial, emblem, 15.5, 800, c.text);
    let micro = rect(emblem.right() - 13.0, emblem.bottom() - 13.0, 15.0, 15.0);
    ui.p.circle(micro.cx(), micro.cy(), 8.5, c.card);
    draw_brand(ui.p, micro.center(12.0, 12.0), brand);
    r.cut_left(10.0);

    // Right circular action buttons: Open URI (if present), Reveal, Copy Password, Copy Username.
    let btn_sz = 26.0;
    let gap = 4.0;
    let has_uri = item.uris.first().is_some_and(|u| !u.trim().is_empty());
    let uri_r = if has_uri {
        let q = r.cut_right(btn_sz).center(btn_sz, btn_sz);
        r.cut_right(gap);
        Some(q)
    } else {
        None
    };
    let rev_r = r.cut_right(btn_sz).center(btn_sz, btn_sz);
    r.cut_right(gap);
    let pw_r = r.cut_right(btn_sz).center(btn_sz, btn_sz);
    r.cut_right(gap);
    let usr_r = r.cut_right(btn_sz).center(btn_sz, btn_sz);
    r.cut_right(6.0);

    // Optional live 6-digit RFC 6238 TOTP pill with smooth countdown ring!
    let totp_box = item
        .totp_secret
        .as_deref()
        .and_then(|sec| compute_totp(sec, now_u))
        .map(|totp| {
            let formatted = if totp.code.len() == 6 {
                format!("{} {}", &totp.code[..3], &totp.code[3..])
            } else {
                totp.code.clone()
            };
            let pw = (ui.p.measure(&formatted, 11.2, 700).ceil() + 30.0).clamp(72.0, 96.0);
            let q = r.cut_right(pw).center(pw, 24.0);
            r.cut_right(6.0);
            (q, formatted, totp.remaining_secs, totp.period)
        });

    // Center: bold item name + username (or revealed password).
    let name_line = fit_line(ui, &item.name, r.w, 13.6, 700);
    ui.text(&name_line, rect(r.x, r.y + 3.0, r.w, 19.0), 13.6, 700, c.text);
    let sub_str = if revealed && !item.password.is_empty() {
        item.password.clone()
    } else if !item.username.is_empty() {
        item.username.clone()
    } else {
        item.provider.label().to_string()
    };
    let sub_line = fit_line(ui, &sub_str, r.w, 11.5, if revealed { 600 } else { 500 });
    ui.text(&sub_line, rect(r.x, r.y + 23.0, r.w, 16.0), 11.5, if revealed { 600 } else { 500 }, if revealed { c.accent } else { c.dim });

    if let Some((q, formatted, rem, period)) = totp_box {
        let frac = (rem as f32 / period.max(1) as f32).clamp(0.0, 1.0);
        let col = if rem <= 5 { c.warn } else { b_col };
        ui.p.fill(q, 12.0, col.alpha(if c.dark { 0.18 } else { 0.12 }));
        ui.p.ring(q.x + 12.0, q.cy(), 5.5, 2.0, frac, col, col.alpha(0.25));
        ui.text(&formatted, rect(q.x + 22.0, q.y, q.w - 26.0, q.h), 11.2, 700, col);
        ui.spot(q, &formatted, 12.0, Act::VaultCopyTotp(item.id.clone()))
            .tip = Some(tr("Copy TOTP").into());
    }

    draw_vault_action(ui, usr_r, g::PERSON, tr("Copy username"), c.dim, Act::VaultCopyUser(item.id.clone()));
    draw_vault_action(ui, pw_r, g::KEY_ICON, tr("Copy password"), c.accent, Act::VaultCopyPassword(item.id.clone()));
    draw_vault_action(
        ui,
        rev_r,
        if revealed { g::EYE_OFF } else { g::EYE },
        if revealed { tr("Hide password") } else { tr("Reveal password") },
        if revealed { c.accent } else { c.dim },
        Act::VaultToggleReveal(item.id.clone()),
    );
    if let (Some(q), Some(uri)) = (uri_r, item.uris.first()) {
        draw_vault_action(ui, q, g::EXTERNAL, tr("Open"), c.dim, Act::VaultOpenUri(uri.clone()));
    }
}

fn draw_vault_action(ui: &mut Ui, r: Rect, glyph: char, label: &'static str, fg: Color, act: Act) {
    ui.p.circle(r.cx(), r.cy(), r.w * 0.5, ui.c.well);
    ui.p.icon(glyph, r, 13.0, fg);
    ui.spot(r, label, r.w * 0.5, act).tip = Some(label.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_unlocked_and_locked_fit_and_route_totp_and_actions_above_row() {
        use lumo_core::config::{VaultAccount, VaultAuthKind, VaultProvider};
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let gfx = lumo_compose::Gfx::new().unwrap();
        let ctx = Ctx { apps: 6, monitor: 0, w: 1366.0, h: 768.0 };

        let mut st = State::new(Default::default(), look);
        st.cfg.vault.accounts.push(VaultAccount {
            id: "bw1".into(),
            provider: VaultProvider::Bitwarden,
            label: "Work".into(),
            email: "ada@work.io".into(),
            server_url: "https://vault.bitwarden.com".into(),
            auth: VaultAuthKind::BitwardenPassword,
            enabled: true,
        });
        // Locked check.
        let (lw, lh) = size(&st, ctx);
        gfx.offscreen(lw.ceil() as u32, lh.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, lw, lh), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::VaultUnlockBitwarden(_))));
            })
        })
        .unwrap();

        // Unlocked check with live TOTP.
        st.vault.unlocked = true;
        st.vault.items.push(VaultItem {
            id: "item-1".into(),
            account_id: "bw1".into(),
            provider: lumo_platform::vault::VaultProvider::Bitwarden,
            name: "GitHub".into(),
            username: "ada@work.io".into(),
            password: "secret".into(),
            totp_secret: Some("JBSWY3DPEHPK3PXP".into()),
            uris: vec!["https://github.com".into()],
            notes: String::new(),
            favorite: true,
        });
        let (uw, uh) = size(&st, ctx);
        gfx.offscreen(uw.ceil() as u32, uh.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, uw, uh), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                let (br, bh) = ui.out.body.expect("unlocked body");
                p.inner(rect(br.x, br.y, br.w, bh), |p| {
                    let mut bui = Ui::new(p, &st, ctx);
                    body(&mut bui);
                    let totp_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::VaultCopyTotp(_))).expect("totp");
                    let rev_idx = bui.out.spots.iter().position(|s| matches!(s.act, Act::VaultToggleReveal(_))).expect("reveal");
                    assert!(totp_idx > 0 && rev_idx > 0);
                });
            })
        })
        .unwrap();
    }
}
