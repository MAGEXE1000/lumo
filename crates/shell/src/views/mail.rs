//! Native IMAP Mail view: authentic multi-color brand provider logos, auto-detected mailbox setup
//! with one-click App Password links, swipeable category tabs (`Inbox`, `Starred`, `Sent`, `Archive`,
//! `Trash`), `Read all`, multi-select delete/read, star/favorite toggles, and rich MIME reader.
use crate::state::*;
use crate::ui::*;
use lumo_compose::Align;
use lumo_core::color::{rgb, Color};
use lumo_core::date::{minutes, Date};
use lumo_core::i18n::{month_short, tr};
use lumo_core::{rect, Rect};
use lumo_platform::mail::{detect_provider, MailBlock, MailFolder, Message, Provider, ProviderPreset, RichBody};

const W: f32 = 436.0;
const PAD: f32 = 18.0;
const MSG_ROW: f32 = 72.0;
const GROUP_HEAD: f32 = 26.0;

const AVATAR_PALETTE: [Color; 7] = [
    rgb(0x38bdf8),
    rgb(0x8b5cf6),
    rgb(0x22c55e),
    rgb(0xf59e0b),
    rgb(0xef4444),
    rgb(0x14b8a6),
    rgb(0xec4899),
];

fn avatar_color(seed: &str) -> Color {
    let mut h = 2166136261u32;
    for b in seed.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    AVATAR_PALETTE[(h as usize) % AVATAR_PALETTE.len()]
}

fn back_target(st: &State) -> What {
    if st.mail_owner == lumo_core::config::Island::Clock {
        What::Notifications
    } else {
        What::Home
    }
}

fn provider_brand(p: Provider) -> MailBrand {
    match p {
        Provider::Gmail => MailBrand::Gmail,
        Provider::Outlook => MailBrand::Outlook,
        Provider::ICloud => MailBrand::ICloud,
        Provider::Yahoo => MailBrand::Yahoo,
        Provider::Fastmail => MailBrand::Fastmail,
        Provider::Proton => MailBrand::Imap,
        Provider::Custom => MailBrand::Imap,
    }
}

fn active_preset(st: &State) -> ProviderPreset {
    if let Some(p) = st.mail.detected {
        return p;
    }
    if let Some(p) = st.mail.provider {
        return ProviderPreset {
            provider: p,
            host: p.default_host(),
            port: p.default_port(),
            setup_url: p.setup_url(),
            setup_label: p.setup_label(),
            hint: p.hint(),
        };
    }
    let draft = st.draft(Field::MailEmail);
    if draft.contains('@') {
        return detect_provider(draft);
    }
    ProviderPreset {
        provider: Provider::Gmail,
        host: Provider::Gmail.default_host(),
        port: Provider::Gmail.default_port(),
        setup_url: Provider::Gmail.setup_url(),
        setup_label: Provider::Gmail.setup_label(),
        hint: Provider::Gmail.hint(),
    }
}

fn filtered_messages(st: &State) -> Vec<&Message> {
    st.mail.visible_messages()
}

fn folder_glyph(f: MailFolder) -> char {
    match f {
        MailFolder::Inbox => g::INBOX,
        MailFolder::Starred => g::STAR,
        MailFolder::Sent => g::SEND,
        MailFolder::Archive => g::ARCHIVE,
        MailFolder::Trash => g::TRASH_FULL,
    }
}

fn group_of(st: &State, utc: i64) -> u8 {
    let offset = st.now - lumo_platform::util::now();
    let msg_day = Date::of(utc + offset);
    let today = st.today();
    if msg_day >= today {
        0
    } else if msg_day == today.add(-1) {
        1
    } else {
        2
    }
}

fn format_time(st: &State, utc: i64) -> String {
    let offset = st.now - lumo_platform::util::now();
    let local = utc + offset;
    let d = Date::of(local);
    let today = st.today();
    if d >= today {
        st.clock(minutes(local))
    } else if d == today.add(-1) {
        tr("Yesterday").to_string()
    } else {
        format!("{} {}", month_short(d.m), d.d)
    }
}

fn inbox_height(st: &State) -> f32 {
    let list = filtered_messages(st);
    if list.is_empty() {
        return 120.0;
    }
    let mut h = 0.0;
    let mut last_group = None;
    for m in list {
        let g = group_of(st, m.at);
        if last_group != Some(g) {
            h += GROUP_HEAD;
            last_group = Some(g);
        }
        h += MSG_ROW;
    }
    h + 8.0
}

fn image_height_for(w: u32, h: u32, max_w: f32) -> f32 {
    if w == 0 || h == 0 {
        return 140.0;
    }
    let aspect = h as f32 / w as f32;
    (max_w * aspect).clamp(72.0, 220.0).round()
}

fn reader_body_height(ui: &Ui, st: &State, uid: u32, msg: &Message, width: f32) -> f32 {
    let inner_w = (width - 24.0).max(120.0);
    if let Some((id, rich)) = &st.mail.open_rich {
        if *id == uid {
            let mut h = 14.0;
            if !rich.blocks.is_empty() {
                for blk in &rich.blocks {
                    match blk {
                        MailBlock::Heading(t) => {
                            h += ui.p.height(t, 15.0, 700, inner_w).ceil() + 10.0;
                        }
                        MailBlock::Paragraph(t) => {
                            h += ui.p.height(t, 13.0, 400, inner_w).ceil() + 10.0;
                        }
                        MailBlock::InlineImage { pixels, .. } => {
                            h += image_height_for(pixels.w, pixels.h, inner_w) + 12.0;
                        }
                        MailBlock::RemoteImage { url, .. } => {
                            if let Some(bmp) = st.mail_image(url) {
                                h += image_height_for(bmp.w, bmp.h, inner_w) + 12.0;
                            } else {
                                h += 52.0 + 10.0;
                            }
                        }
                    }
                }
            } else {
                let text = if !rich.text.trim().is_empty() { rich.text.as_str() } else { msg.snippet.as_str() };
                h += ui.p.height(text, 13.0, 400, inner_w).ceil() + 12.0;
            }
            if !rich.links.is_empty() {
                h += 8.0 + 22.0 + rich.links.len().min(8) as f32 * 38.0;
            }
            if !rich.attachments.is_empty() {
                h += 8.0 + 22.0 + rich.attachments.len().min(6) as f32 * 40.0;
            }
            return h + 14.0;
        }
    }
    let body_text = match &st.mail.open_body {
        Some((id, text)) if *id == uid && !text.trim().is_empty() => text.as_str(),
        _ if !msg.snippet.is_empty() => msg.snippet.as_str(),
        _ => tr("Loading message…"),
    };
    ui.p.height(body_text, 13.0, 400, inner_w).ceil() + 28.0
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let accounts = st.mail_accounts();
    let h = if st.mail.setup {
        let preset = active_preset(st);
        let custom = if st.mail.custom_imap || preset.provider == Provider::Custom { 48.0 } else { 0.0 };
        let setup_btn = if !preset.setup_url.is_empty() { 38.0 } else { 0.0 };
        let err = if st.mail.error.is_some() { 44.0 } else { 0.0 };
        let existing = if accounts.is_empty() { 0.0 } else { 30.0 + accounts.len().min(2) as f32 * 48.0 };
        PAD * 2.0 + 36.0 + 10.0 + 118.0 + 10.0 + 76.0 + 10.0 + 108.0 + custom + 8.0 + 30.0 + setup_btn + err + 42.0 + 24.0 + existing
    } else if accounts.is_empty() {
        382.0
    } else if st.mail.open_uid.is_some() {
        if st.mail.forward_open {
            664.0
        } else if st.mail.reply_open {
            628.0
        } else {
            568.0
        }
    } else if st.mail.selecting {
        612.0
    } else {
        578.0
    };
    (W, h.min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));
    let accounts = st.mail_accounts();

    if st.mail.setup {
        draw_setup(ui, a, &accounts);
    } else if accounts.is_empty() {
        draw_empty(ui, a);
    } else if let Some(uid) = st.mail.open_uid {
        draw_reader(ui, a, uid);
    } else {
        draw_inbox(ui, a, c);
    }
}

/// Layered 3-tile hero card with authentic multi-color Direct2D provider brand emblems.
/// Elevates `focus` (when chosen or auto-detected) to the center hero tile!
fn draw_hero(ui: &Ui, card: Rect, focus: Option<Provider>, title: &str, subtitle: &str) {
    let c = ui.c;
    let rad = (c.card_radius + 3.0).min(18.0);
    let mono = c.color_theme == lumo_core::color::ColorTheme::Monochrome;
    let top_col = if c.dark {
        if mono { c.raised } else { c.card.mix(c.accent, 0.20) }
    } else if mono {
        c.solid.mix(c.card, 0.50)
    } else {
        c.card.mix(c.accent, 0.08)
    };
    ui.p.fill_gradient(card, rad, &[(0.0, top_col), (1.0, c.card)], false);
    ui.p.stroke(card, rad, 1.0, c.line);

    let cx = card.cx();
    let cy = card.y + 40.0;
    let ring = if c.dark { c.solid.alpha(0.88) } else { Color::WHITE.alpha(0.95) };

    match focus {
        None | Some(Provider::Gmail) => {
            draw_mail_hero_stack(ui.p, (cx, cy), ring);
        }
        Some(p) => {
            let center_brand = provider_brand(p);
            let (left_b, right_b) = match p {
                Provider::Outlook => (MailBrand::Gmail, MailBrand::ICloud),
                Provider::ICloud => (MailBrand::Outlook, MailBrand::Gmail),
                Provider::Yahoo => (MailBrand::Gmail, MailBrand::Outlook),
                Provider::Fastmail => (MailBrand::Gmail, MailBrand::ICloud),
                Provider::Proton => (MailBrand::Gmail, MailBrand::ICloud),
                Provider::Custom => (MailBrand::Gmail, MailBrand::Outlook),
                Provider::Gmail => (MailBrand::Outlook, MailBrand::ICloud),
            };
            let left_t = rect(cx - 58.0, cy - 16.0, 38.0, 38.0);
            let right_t = rect(cx + 20.0, cy - 16.0, 38.0, 38.0);
            let center_t = rect(cx - 24.0, cy - 24.0, 48.0, 48.0);
            draw_provider_badge(ui.p, left_b, left_t, true);
            draw_provider_badge(ui.p, right_b, right_t, true);
            ui.p.fill(center_t.inset(-3.0, -3.0), 16.0, ring);
            draw_provider_badge(ui.p, center_brand, center_t, true);
        }
    }

    ui.center(title, rect(card.x + 14.0, card.y + 70.0, card.w - 28.0, 21.0), 15.0, 700, c.text);
    ui.center(subtitle, rect(card.x + 14.0, card.y + 92.0, card.w - 28.0, 18.0), 11.8, 500, c.dim);
}

fn draw_empty(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let blue = c.accent;
    let mut head = a.cut_top(36.0);
    a.cut_top(14.0);
    let back = head.cut_left(36.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::BACK, back, 17.0, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(back_target(st)));
    head.cut_left(10.0);
    ui.enter_heading("mail:hdr:empty", tr("Mail"), head, 18.0, 700, c.text, Align::Left);

    draw_hero(
        ui,
        a.cut_top(126.0),
        None,
        tr("All your email in one place"),
        tr("Read and triage email right from your bar"),
    );
    a.cut_top(14.0);

    // Connect action card.
    let btn = a.cut_top(68.0);
    ui.card(btn);
    ui.spot(btn, tr("Connect a mailbox"), c.card_radius, Act::MailSetup(true));
    let mut row = btn.inset(14.0, 0.0);
    let plus = row.cut_left(38.0).center(36.0, 36.0);
    ui.p.circle(plus.cx(), plus.cy(), 18.0, blue);
    ui.p.icon(g::ADD, plus, 16.5, ink_on(blue));
    row.cut_left(12.0);
    ui.p.icon(g::RIGHT, row.cut_right(18.0), 13.0, c.dim);
    ui.text(tr("Connect a mailbox"), rect(row.x, row.y + 13.0, row.w, 21.0), 14.0, 700, c.text);
    ui.text("Gmail, Outlook, iCloud, Yahoo, Fastmail & IMAP", rect(row.x, row.y + 35.0, row.w, 17.0), 11.8, 500, c.dim);

    a.cut_top(16.0);
    let mut sec = a.cut_top(22.0).center(310.0, 20.0);
    ui.p.icon(g::LOCK, sec.cut_left(16.0), 12.5, c.faint);
    sec.cut_left(6.0);
    ui.text(tr("Stored safely in the Windows vault on this PC"), sec, 11.5, 500, c.faint);
}

fn draw_setup(ui: &mut Ui, mut a: Rect, accounts: &[lumo_platform::mail::Account]) {
    let (st, c) = (ui.st, ui.c);
    let blue = c.accent;
    let preset = active_preset(st);
    let prov = preset.provider;

    let mut head = a.cut_top(36.0);
    a.cut_top(10.0);
    let back = head.cut_left(36.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::BACK, back, 17.0, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::MailSetup(false));
    head.cut_left(10.0);

    // Show auto-detected provider badge when typing an email address.
    if st.draft(Field::MailEmail).contains('@') {
        let det_lbl = if prov == Provider::Custom { tr("Custom IMAP") } else { prov.label() };
        let dw = ui.p.measure(det_lbl, 11.5, 700).ceil() + 26.0;
        let db = head.cut_right(dw).center(dw, 26.0);
        ui.p.fill(db, 13.0, c.accent.alpha(0.18));
        let mut di = db.inset(7.0, 0.0);
        draw_provider_badge(ui.p, provider_brand(prov), di.cut_left(14.0).center(14.0, 14.0), true);
        di.cut_left(5.0);
        ui.text(det_lbl, di, 11.5, 700, c.accent);
        head.cut_right(6.0);
    }
    ui.enter_heading("mail:hdr:setup", tr("Mailboxes"), head, 18.0, 700, c.text, Align::Left);

    // Authentic multi-color 3-tile brand hero banner.
    draw_hero(
        ui,
        a.cut_top(118.0),
        Some(prov),
        tr("All your email in one place"),
        "Gmail, Outlook, iCloud, Yahoo, Fastmail & IMAP",
    );
    a.cut_top(10.0);

    // 3×2 + Proton Mail provider selector chips with authentic vector brand emblems.
    let grid: [&[(Provider, &str)]; 2] = [
        &[(Provider::Gmail, "Gmail"), (Provider::Outlook, "Outlook"), (Provider::ICloud, "iCloud"), (Provider::Proton, "Proton")],
        &[(Provider::Yahoo, "Yahoo"), (Provider::Fastmail, "Fastmail"), (Provider::Custom, "IMAP")],
    ];
    let sel_bg = if c.dark { c.accent.mix(rgb(0x0d1117), 0.72) } else { c.accent.alpha(0.16) };
    for (ri, row_items) in grid.iter().enumerate() {
        let row = a.cut_top(35.0);
        for ((p_kind, lbl), cell) in row_items.iter().zip(row.columns(row_items.len(), 6.0)) {
            let on = (*p_kind == Provider::Custom && st.mail.custom_imap) || (!st.mail.custom_imap && prov == *p_kind);
            let rad = 11.0;
            ui.p.fill(cell, rad, if on { sel_bg } else { c.card });
            if on {
                ui.p.stroke(cell, rad, 1.3, c.accent.alpha(0.65));
            }
            let mut ci = cell.inset(7.0, 0.0);
            if *p_kind == Provider::Proton {
                draw_brand(ui.p, ci.cut_left(18.0).center(17.0, 17.0), Brand::ProtonMail);
            } else {
                draw_provider_badge(ui.p, provider_brand(*p_kind), ci.cut_left(18.0).center(17.0, 17.0), true);
            }
            ci.cut_left(5.0);
            ui.text(lbl, ci, 11.8, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
            ui.spot(cell, lbl, rad, Act::MailProvider(*p_kind)).role = Role::Radio(on);
        }
        if ri == 0 {
            a.cut_top(6.0);
        }
    }
    if prov == Provider::Proton {
        a.cut_top(6.0);
        let note = a.cut_top(22.0);
        let bridge_txt = if st.proton_bridge_detected {
            tr("Proton Mail Bridge detected (127.0.0.1:1143)")
        } else {
            tr("Requires Proton Mail Bridge running on 127.0.0.1:1143")
        };
        ui.text(
            &super::ai::fit_line(ui, bridge_txt, note.w - 8.0, 11.2, 600),
            note.inset(4.0, 0.0),
            11.2,
            600,
            if st.proton_bridge_detected { c.good } else { c.dim },
        );
    }
    a.cut_top(10.0);

    // Unified recessed credentials card.
    let show_custom = st.mail.custom_imap || prov == Provider::Custom;
    let form_h = if show_custom { 156.0 } else { 108.0 };
    let form = a.cut_top(form_h);
    ui.card(form);
    let mut fi = form.inset(10.0, 10.0);
    ui.field(fi.cut_top(40.0), Field::MailEmail, tr("Email address"), Some(g::MAIL), 13.5);
    fi.cut_top(8.0);
    ui.field(fi.cut_top(40.0), Field::MailPassword, tr("App password"), Some(g::KEY), 13.5);
    if show_custom {
        fi.cut_top(8.0);
        let mut imap = fi.cut_top(40.0);
        let port = imap.cut_right(86.0);
        imap.cut_right(8.0);
        ui.field(imap, Field::MailHost, "imap.example.com", Some(g::GLOBE), 12.5);
        ui.field(port, Field::MailPort, "993", None, 12.5);
    }
    a.cut_top(8.0);

    // Provider hint + clickable one-click App Password setup button!
    let hint_row = a.cut_top(28.0).inset(4.0, 0.0);
    ui.para(tr(preset.hint), hint_row, 11.3, c.dim);
    if !preset.setup_url.is_empty() {
        a.cut_top(4.0);
        let setup_r = a.cut_top(34.0);
        let rad = 11.0;
        ui.p.fill(setup_r, rad, c.card);
        ui.p.stroke(setup_r, rad, 1.0, c.accent.alpha(0.35));
        let mut sr = setup_r.inset(12.0, 0.0);
        draw_provider_badge(ui.p, provider_brand(prov), sr.cut_left(18.0).center(17.0, 17.0), true);
        sr.cut_left(8.0);
        ui.p.icon(g::EXTERNAL, sr.cut_right(16.0), 13.5, c.accent);
        sr.cut_right(4.0);
        let lbl = tr(preset.setup_label);
        ui.text(lbl, sr, 12.2, 700, c.accent);
        ui.spot(setup_r, lbl, rad, Act::MailOpenSetup);
    }
    a.cut_top(8.0);

    if let Some(err) = &st.mail.error {
        let eb = a.cut_top(36.0);
        ui.p.fill(eb, 11.0, c.bad.alpha(0.16));
        ui.p.stroke(eb, 11.0, 1.0, c.bad.alpha(0.32));
        ui.text(err, eb.inset(12.0, 0.0), 12.0, 600, c.bad);
        a.cut_top(8.0);
    }

    // Full-width vibrant Connect CTA.
    let cta = a.cut_top(42.0);
    ui.p.fill(cta, cta.h / 2.0, blue);
    let cta_lbl = if st.mail.syncing { tr("Connecting…") } else { tr("Connect mailbox") };
    ui.center(cta_lbl, cta, 14.0, 700, ink_on(blue));
    ui.spot(cta, cta_lbl, cta.h / 2.0, Act::MailConnect);

    a.cut_top(8.0);
    let note_r = a.cut_top(16.0);
    ui.center(tr("Saved in Windows Credential Manager · never leaves this PC"), note_r, 10.8, 500, c.faint);

    // Connected accounts list.
    if !accounts.is_empty() && a.h >= 68.0 {
        a.cut_top(8.0);
        ui.text(tr("Connected mailboxes"), a.cut_top(20.0).inset(4.0, 0.0), 12.0, 700, c.dim);
        for acc in accounts.iter().take(2) {
            if a.h < 46.0 {
                break;
            }
            let r = a.cut_top(46.0).inset(0.0, 3.0);
            ui.card(r);
            let mut row = r.inset(11.0, 0.0);
            let acc_p = acc.provider.unwrap_or_else(|| Provider::infer(&acc.email));
            draw_provider_badge(ui.p, provider_brand(acc_p), row.cut_left(22.0).center(20.0, 20.0), true);
            row.cut_left(9.0);
            ui.icon_button(row.cut_right(30.0).center(28.0, 28.0), g::DELETE, tr("Delete"), Act::MailRemove(acc.email.clone()));
            row.cut_right(6.0);
            ui.text(&acc.email, rect(row.x, row.y + 4.0, row.w, 18.0), 12.8, 700, c.text);
            ui.text(tr("Up to date"), rect(row.x, row.y + 21.0, row.w, 15.0), 11.2, 600, c.good);
        }
    }
}

fn draw_inbox(ui: &mut Ui, mut a: Rect, c: lumo_core::color::Palette) {
    let st = ui.st;
    let unread = st.mail.unread_count();
    let mut head = a.cut_top(36.0);
    a.cut_top(10.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::BACK, back, 17.0, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(back_target(st)));
    head.cut_left(10.0);

    // Compact right header action circles: Accounts, Refresh, Select, Read all.
    let add_r = head.cut_right(32.0).center(32.0, 32.0);
    ui.p.circle(add_r.cx(), add_r.cy(), 16.0, c.card);
    ui.p.icon(g::SETTINGS, add_r, 15.5, c.text);
    ui.spot(add_r, tr("Mailboxes"), 16.0, Act::MailSetup(true)).tip = Some(tr("Mailboxes").into());
    head.cut_right(5.0);

    let ref_r = head.cut_right(32.0).center(32.0, 32.0);
    ui.p.circle(ref_r.cx(), ref_r.cy(), 16.0, c.card);
    ui.p.icon(g::REFRESH, ref_r, 15.5, if st.mail.syncing || st.mail.folder_loading { c.accent } else { c.text });
    ui.spot(ref_r, tr("Refresh"), 16.0, Act::MailRefresh).tip = Some(tr("Refresh").into());
    head.cut_right(5.0);

    let sel_on = st.mail.selecting;
    let sel_r = head.cut_right(32.0).center(32.0, 32.0);
    ui.p.circle(sel_r.cx(), sel_r.cy(), 16.0, if sel_on { c.accent } else { c.card });
    ui.p.icon(g::CHECK_SQUARE, sel_r, 15.5, if sel_on { c.on_accent } else { c.text });
    let ss = ui.spot(sel_r, tr("Select"), 16.0, Act::MailToggleSelectMode);
    ss.role = Role::Toggle(sel_on);
    ss.tip = Some(tr("Select").into());
    head.cut_right(5.0);

    let ra_r = head.cut_right(32.0).center(32.0, 32.0);
    ui.p.circle(ra_r.cx(), ra_r.cy(), 16.0, c.card);
    ui.p.icon(g::MAIL_OPEN, ra_r, 15.5, if unread > 0 { c.accent } else { c.dim });
    ui.spot(ra_r, tr("Read all"), 16.0, Act::MailMarkAllRead).tip = Some(tr("Read all").into());
    head.cut_right(8.0);

    let mail_lbl = tr("Mail");
    let title_w = ui.p.measure(mail_lbl, 18.0, 700).ceil() + 8.0;
    ui.enter_heading("mail:hdr:title", mail_lbl, head.cut_left(title_w), 18.0, 700, c.text, Align::Left);
    if unread > 0 {
        let badge = unread.to_string();
        let bw = (ui.p.measure(&badge, 11.0, 700).ceil() + 12.0).max(22.0);
        let br = head.cut_left(bw).center(bw, 20.0);
        ui.p.fill(br, 10.0, c.accent);
        ui.center(&badge, br, 11.0, 700, c.on_accent);
    } else if st.mail.syncing || st.mail.folder_loading {
        ui.enter_text_line("mail:hdr:sync", tr("Syncing…"), head, 12.0, 600, c.dim, Align::Left, 1);
    }

    // Compact multi-account pill row (`All` + each connected mailbox with authentic brand mark + `+`).
    let mail_accts = st.mail_accounts();
    if !mail_accts.is_empty() {
        let mut acct_row = a.cut_top(26.0);
        a.cut_top(8.0);

        let plus_r = acct_row.cut_right(26.0).center(26.0, 26.0);
        ui.p.circle(plus_r.cx(), plus_r.cy(), 13.0, c.card);
        ui.p.icon(g::PLUS, plus_r, 13.5, c.text);
        ui.spot(plus_r, tr("Add mailbox"), 13.0, Act::OpenAccounts(AccountsTab::Mail))
            .tip = Some(tr("Add mailbox").into());
        acct_row.cut_right(6.0);

        let mut x = acct_row.x;
        let all_on = st.mail.active_account.is_none();
        let all_lbl = tr("All");
        let all_w = (ui.p.measure(all_lbl, 11.2, 700).ceil() + 20.0).max(40.0);
        let all_r = rect(x, acct_row.y, all_w, acct_row.h);
        ui.p.fill(all_r, 13.0, if all_on { c.accent } else { c.card });
        ui.center(all_lbl, all_r, 11.2, if all_on { 700 } else { 600 }, if all_on { c.on_accent } else { c.text });
        ui.spot(all_r, all_lbl, 13.0, Act::MailSelectAccount(None)).role = Role::Radio(all_on);
        x += all_w + 5.0;

        for acc in &mail_accts {
            let rem = acct_row.right() - x;
            if rem < 56.0 {
                break;
            }
            let on = st.mail.active_account.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(&acc.email));
            let lbl = st.mail_account_label(&acc.email);
            let prov = detect_provider(&acc.email).provider;
            let brand = match prov {
                Provider::Gmail => Brand::Gmail,
                Provider::Outlook => Brand::Outlook,
                Provider::ICloud => Brand::ICloud,
                Provider::Yahoo => Brand::Yahoo,
                Provider::Fastmail => Brand::Fastmail,
                Provider::Proton => Brand::ProtonMail,
                Provider::Custom => Brand::Custom,
            };
            let w = (14.0 + 5.0 + ui.p.measure(&lbl, 11.2, 700).ceil() + 16.0).min(rem).min(138.0);
            let pill = rect(x, acct_row.y, w, acct_row.h);
            ui.p.fill(pill, 13.0, if on { c.accent } else { c.card });
            let mut pi = pill.inset(7.0, 0.0);
            draw_brand(ui.p, pi.cut_left(14.0).center(13.5, 13.5), brand);
            pi.cut_left(5.0);
            let fitted = super::ai::fit_line(ui, &lbl, pi.w, 11.2, if on { 700 } else { 600 });
            ui.text(&fitted, pi, 11.2, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
            ui.spot(pill, &lbl, 13.0, Act::MailSelectAccount(Some(acc.email.clone()))).role = Role::Radio(on);
            x += w + 5.0;
        }
    }

    // Swipeable Category Tabs bar (`Inbox`, `Starred`, `Sent`, `Archive`, `Trash` — GPU sliding `TabPill` + `tab_spot`!).
    let tab_bar = a.cut_top(38.0);
    a.cut_top(8.0);
    ui.p.fill(tab_bar, 13.0, c.well);
    let cells = tab_bar.inset(3.0, 3.0).columns(MailFolder::ALL.len(), 3.0);
    if let Some((_, active_cell)) = MailFolder::ALL.into_iter().zip(&cells).find(|(f, _)| st.mail.folder == *f) {
        ui.tab_pill(0x4d41_494c_464f_4c44, *active_cell, 10.0, c.raised);
    }
    for (folder, cell) in MailFolder::ALL.into_iter().zip(cells) {
        let on = st.mail.folder == folder;
        let lbl = tr(folder.label());
        let icon_col = if on {
            if folder == MailFolder::Starred { c.warn } else { c.accent }
        } else {
            c.dim
        };
        ui.p.icon(folder_glyph(folder), rect(cell.x, cell.y + 3.0, cell.w, 16.0), 13.5, icon_col);
        ui.center(lbl, rect(cell.x + 1.0, cell.bottom() - 15.0, cell.w - 2.0, 13.0), 9.8, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
        ui.tab_spot(cell, lbl, on, Act::MailFolder(folder));
    }

    // Compact All / Unread filter strip when not in multi-select mode, OR Multi-Select Action Bar when selecting!
    if st.mail.selecting {
        let sel_bar = a.cut_top(38.0);
        a.cut_top(8.0);
        ui.p.fill(sel_bar, 12.0, c.card);
        let mut sb = sel_bar.inset(8.0, 0.0);
        let n_sel = st.mail.selected.len();

        let del_lbl = if n_sel > 0 { format!("{} ({n_sel})", tr("Delete")) } else { tr("Delete").to_string() };
        let dw = (ui.p.measure(&del_lbl, 11.5, 700).ceil() + 26.0).min(116.0);
        let del_r = sb.cut_right(dw).center(dw, 26.0);
        ui.p.fill(del_r, 13.0, if n_sel > 0 { c.bad } else { c.track });
        ui.center(&del_lbl, del_r, 11.5, 700, if n_sel > 0 { ink_on(c.bad) } else { c.faint });
        if n_sel > 0 {
            ui.spot(del_r, &del_lbl, 13.0, Act::MailDeleteSelected);
        }
        sb.cut_right(5.0);

        let rd_r = sb.cut_right(28.0).center(26.0, 26.0);
        ui.p.circle(rd_r.cx(), rd_r.cy(), 13.0, c.track);
        ui.p.icon(g::MAIL_OPEN, rd_r, 13.5, if n_sel > 0 { c.text } else { c.faint });
        if n_sel > 0 {
            ui.spot(rd_r, tr("Mark read"), 13.0, Act::MailMarkSelectedRead).tip = Some(tr("Mark read").into());
        }
        sb.cut_right(5.0);

        let sa_lbl = tr("Select all");
        let saw = ui.p.measure(sa_lbl, 11.2, 600).ceil() + 18.0;
        let sa_r = sb.cut_right(saw).center(saw, 26.0);
        ui.p.fill(sa_r, 13.0, c.track);
        ui.center(sa_lbl, sa_r, 11.2, 600, c.text);
        ui.spot(sa_r, sa_lbl, 13.0, Act::MailSelectAll);
        sb.cut_right(6.0);

        let count_lbl = tr("{} selected").replace("{}", &n_sel.to_string());
        ui.text(&count_lbl, sb, 12.0, 700, c.accent);
    } else if st.mail.folder == MailFolder::Inbox {
        let unread_lbl = if unread > 0 { format!("{} ({unread})", tr("Unread")) } else { tr("Unread").to_string() };
        ui.segments(
            a.cut_top(32.0),
            &[
                (tr("All").to_string(), !st.mail.unread_only, Act::MailFilter(false)),
                (unread_lbl, st.mail.unread_only, Act::MailFilter(true)),
            ],
        );
        a.cut_top(8.0);
    }

    if let Some(err) = &st.mail.error {
        let eb = a.cut_top(34.0);
        ui.p.fill(eb, 10.0, c.bad.alpha(0.16));
        ui.text(err, eb.inset(10.0, 0.0), 12.0, 600, c.bad);
        a.cut_top(8.0);
    }

    let list = filtered_messages(st);
    // Show a slim M3 Expressive GPU indeterminate wavy progress line right above the list while refreshing.
    if (st.mail.syncing || st.mail.folder_loading) && !list.is_empty() {
        let bar = a.cut_top(15.0);
        a.cut_top(4.0);
        ui.wavy_progress("mail:sync:bar", bar, -1.0, c.accent, c.track, true);
    }

    // ALWAYS declare `ui.out.body` for the active folder deck so switching ANY two tabs
    // (`Inbox`/`Starred`/`Sent`/`Archive`/`Trash`) glides & bounces cleanly via `swipe_deck_transition`.
    ui.out.body = Some((a, inbox_height(st).max(a.h)));
}

fn draw_reader(ui: &mut Ui, mut a: Rect, uid: u32) {
    let (st, c) = (ui.st, ui.c);
    let Some(msg) = st
        .mail
        .visible_messages()
        .into_iter()
        .find(|m| m.uid == uid)
        .or_else(|| st.mail.messages.iter().find(|m| m.uid == uid))
        .cloned()
    else {
        ui.empty(a, g::MAIL, tr("Message unavailable"), "");
        return;
    };
    let rich = st.mail.open_rich.as_ref().filter(|(id, _)| *id == uid).map(|(_, r)| r);

    // Top header: Back | Mail | Mark read/unread | Star.
    let mut head = a.cut_top(34.0);
    a.cut_top(8.0);
    let back = head.cut_left(34.0).center(32.0, 32.0);
    ui.p.circle(back.cx(), back.cy(), 16.0, c.card);
    ui.p.icon(g::BACK, back, 16.0, c.text);
    ui.spot(back, tr("Back"), 16.0, Act::MailBack);
    head.cut_left(8.0);

    let star_r = head.cut_right(30.0).center(28.0, 28.0);
    ui.p.circle(star_r.cx(), star_r.cy(), 14.0, c.card);
    ui.p.icon(if msg.starred { g::STAR_FILLED } else { g::STAR }, star_r, 14.5, if msg.starred { c.warn } else { c.dim });
    ui.spot(star_r, tr("Star"), 14.0, Act::MailStar(uid)).role = Role::Toggle(msg.starred);
    head.cut_right(6.0);

    let mark_lbl = if msg.unread { tr("Mark read") } else { tr("Unread") };
    let mw = ui.p.measure(mark_lbl, 12.0, 600).ceil() + 24.0;
    ui.button(head.cut_right(mw).center(mw, 28.0), None, mark_lbl, Kind::Normal, Act::MailMarkUnread(uid, !msg.unread));
    head.cut_right(6.0);
    ui.enter_heading("mail:hdr:reader", tr("Mail"), head, 16.0, 700, c.text, Align::Left);

    // Full-width wrapped Subject line.
    let subj = rich
        .filter(|r| !r.subject.is_empty())
        .map_or(msg.subject.as_str(), |r| r.subject.as_str());
    let subj = if subj.is_empty() { tr("(No subject)") } else { subj };
    let subj_h = ui.p.height(subj, 15.5, 700, a.w - 4.0).ceil().clamp(22.0, 44.0);
    ui.p.text(
        subj,
        a.cut_top(subj_h).inset(2.0, 0.0),
        lumo_compose::TextStyle { size: 15.5, weight: 700, align: lumo_compose::Align::Left, color: c.text, wrap: true },
    );
    a.cut_top(8.0);

    // Sender & MIME metadata header card.
    let has_to = rich.is_some_and(|r| !r.to.is_empty());
    let scard_h = if has_to { 74.0 } else { 58.0 };
    let scard = a.cut_top(scard_h);
    ui.card(scard);
    let mut sr = scard.inset(12.0, 8.0);
    let from_name = rich.filter(|r| !r.from_name.is_empty()).map_or(msg.from_name.as_str(), |r| r.from_name.as_str());
    let from_addr = rich.filter(|r| !r.from_addr.is_empty()).map_or(msg.from_email.as_str(), |r| r.from_addr.as_str());
    let sender = if from_name.is_empty() { from_addr } else { from_name };

    let av = sr.cut_left(38.0).center(38.0, 38.0);
    let col = avatar_color(sender);
    ui.p.circle(av.cx(), av.cy(), 19.0, col);
    let initial: String = sender.chars().next().unwrap_or('M').to_uppercase().collect();
    ui.center(&initial, av, 15.0, 700, ink_on(col));
    sr.cut_left(10.0);

    let time = format_time(st, msg.at);
    let tw = ui.p.measure(&time, 11.5, 500) + 6.0;
    ui.right(&time, rect(sr.right() - tw, sr.y + 2.0, tw, 17.0), 11.5, 500, c.faint);
    ui.text(sender, rect(sr.x, sr.y + 1.0, (sr.w - tw - 4.0).max(40.0), 19.0), 13.8, 700, c.text);
    ui.text(from_addr, rect(sr.x, sr.y + 21.0, sr.w, 16.5), 11.5, 500, c.dim);
    if let Some(r) = rich.filter(|r| !r.to.is_empty()) {
        let to_line = format!("{} {}", tr("To:"), r.to);
        ui.text(&to_line, rect(sr.x, sr.y + 38.0, sr.w, 16.0), 11.2, 500, c.faint);
    }
    a.cut_top(10.0);

    // Sleek Floating Bottom Action Island (Reply | Forward | Delete | Unsubscribe or Mark unread),
    // expanding cleanly upward into inline Reply or Forward composers!
    let can_unsub = rich.is_some_and(|r| r.list_unsubscribe_url.is_some() || r.list_unsubscribe_mailto.is_some());
    let status_txt = st
        .mail
        .reply_status
        .as_deref()
        .or(st.mail.forward_status.as_deref())
        .or(st.mail.unsub_status.as_deref());
    let composer_h = if st.mail.forward_open {
        118.0 + if st.mail.forward_sending { 20.0 } else { 0.0 }
    } else if st.mail.reply_open {
        76.0 + if st.mail.reply_sending { 20.0 } else { 0.0 }
    } else {
        0.0
    };
    let status_h = if st.mail.unsubscribing || status_txt.is_some() { 30.0 } else { 0.0 };
    let dock_h = 46.0 + composer_h + status_h;
    let dock = a.cut_bottom(dock_h);
    a.cut_bottom(10.0);

    // Subtle floating pill elevation backdrop + crisp hairline rim.
    let dock_rad = if composer_h > 0.0 { 18.0 } else { 23.0 };
    ui.p.fill(dock.inset(-1.0, -1.0), dock_rad + 1.0, Color::BLACK.alpha(if c.dark { 0.24 } else { 0.07 }));
    ui.p.fill(dock, dock_rad, c.raised);
    ui.p.stroke(dock, dock_rad, 1.0, c.line);

    let mut di = dock.inset(8.0, 6.0);
    // Optional status / unsubscribe progress banner inside top of floating dock.
    if st.mail.unsubscribing {
        let ub = di.cut_top(24.0);
        di.cut_top(6.0);
        let mut ui_r = ub.inset(6.0, 0.0);
        let ulbl = tr("Unsubscribing…");
        let uw = ui.p.measure(ulbl, 11.5, 600).ceil() + 10.0;
        ui.text(ulbl, ui_r.cut_left(uw), 11.5, 600, c.accent);
        ui.wavy_progress("mail:unsub:bar", ui_r.center(ui_r.w, 15.0), -1.0, c.accent, c.track, true);
    } else if let Some(status) = status_txt {
        let sb = di.cut_top(24.0);
        di.cut_top(6.0);
        let is_err = status.to_ascii_lowercase().contains("fail") || status.to_ascii_lowercase().contains("error") || status.to_ascii_lowercase().contains("missing");
        let col = if is_err { c.bad } else { c.good };
        ui.p.fill(sb, 10.0, col.alpha(0.14));
        ui.text(status, sb.inset(10.0, 0.0), 11.5, 600, col);
    }

    // Expanded inline Reply composer.
    if st.mail.reply_open {
        let mut ci = di.cut_top(composer_h).inset(4.0, 2.0);
        let mut hdr = ci.cut_top(18.0);
        let close_r = hdr.cut_right(18.0).center(18.0, 18.0);
        ui.p.icon(g::CLOSE, close_r, 11.5, c.dim);
        ui.spot(close_r, tr("Close"), 9.0, Act::MailReplyToggle).tip = Some(tr("Close").into());
        let target = rich.filter(|r| !r.reply_to.is_empty()).map_or(from_addr, |r| r.reply_to.as_str());
        let to_hdr = tr("Reply to {}").replace("{}", target);
        ui.text(&to_hdr, hdr, 11.2, 600, c.dim);
        ci.cut_top(6.0);

        let mut row = ci.cut_top(36.0);
        let send_lbl = tr("Send");
        let sw = (ui.p.measure(send_lbl, 12.0, 700).ceil() + 36.0).max(76.0);
        let send_r = row.cut_right(sw);
        let has_txt = !st.draft(Field::MailReply).trim().is_empty() && !st.mail.reply_sending;
        ui.p.fill(send_r, 12.0, if has_txt { c.accent } else { c.track });
        let sfg = if has_txt { c.on_accent } else { c.faint };
        let mut si = send_r.inset(10.0, 0.0);
        ui.p.icon(g::SEND, si.cut_left(14.0), 13.5, sfg);
        si.cut_left(5.0);
        ui.text(send_lbl, si, 12.0, 700, sfg);
        if has_txt {
            ui.spot(send_r, send_lbl, 12.0, Act::MailReplySend);
        }
        row.cut_right(8.0);
        ui.field(row, Field::MailReply, tr("Write a quick reply…"), None, 12.5);

        if st.mail.reply_sending {
            ci.cut_top(4.0);
            ui.wavy_progress("mail:reply:send", ci.cut_top(16.0), -1.0, c.accent, c.track, true);
        }
        di.cut_top(4.0);
    } else if st.mail.forward_open {
        // Expanded inline Forward / Resend composer.
        let mut ci = di.cut_top(composer_h).inset(4.0, 2.0);
        let mut hdr = ci.cut_top(18.0);
        let close_r = hdr.cut_right(18.0).center(18.0, 18.0);
        ui.p.icon(g::CLOSE, close_r, 11.5, c.dim);
        ui.spot(close_r, tr("Close"), 9.0, Act::MailForwardToggle).tip = Some(tr("Close").into());
        ui.text(tr("Forward message"), hdr, 11.2, 700, c.dim);
        ci.cut_top(6.0);

        ui.field(ci.cut_top(36.0), Field::MailForwardTo, tr("Recipient email"), Some(g::MAIL), 12.5);
        ci.cut_top(6.0);

        let mut row = ci.cut_top(36.0);
        let send_lbl = tr("Forward");
        let sw = (ui.p.measure(send_lbl, 12.0, 700).ceil() + 44.0).max(96.0);
        let send_r = row.cut_right(sw);
        let has_to = st.draft(Field::MailForwardTo).trim().contains('@') && !st.mail.forward_sending;
        ui.p.fill(send_r, 12.0, if has_to { c.accent } else { c.track });
        let sfg = if has_to { c.on_accent } else { c.faint };
        let mut si = send_r.inset(10.0, 0.0);
        ui.p.icon(g::FORWARD, si.cut_left(14.0), 13.5, sfg);
        si.cut_left(5.0);
        ui.text(send_lbl, si, 12.0, 700, sfg);
        if has_to {
            ui.spot(send_r, send_lbl, 12.0, Act::MailForwardSend);
        }
        row.cut_right(8.0);
        ui.field(row, Field::MailForwardNote, tr("Add a note…"), None, 12.5);

        if st.mail.forward_sending {
            ci.cut_top(4.0);
            ui.wavy_progress("mail:fwd:send", ci.cut_top(16.0), -1.0, c.accent, c.track, true);
        }
        di.cut_top(4.0);
    }

    // Bottom floating pill button row: Reply | Forward | Unsubscribe | Delete.
    let mut bar = di.cut_bottom(34.0);
    let del_r = bar.cut_right(34.0).center(32.0, 32.0);
    ui.p.circle(del_r.cx(), del_r.cy(), 16.0, c.bad.alpha(if c.dark { 0.16 } else { 0.10 }));
    ui.p.icon(g::DELETE, del_r, 15.0, c.bad);
    ui.spot(del_r, tr("Delete"), 16.0, Act::MailDelete(uid)).tip = Some(tr("Delete").into());
    bar.cut_right(6.0);

    let mut actions: Vec<(char, &str, bool, bool, Act)> = vec![
        (g::REPLY, tr("Reply"), st.mail.reply_open, false, Act::MailReplyToggle),
        (g::FORWARD, tr("Forward"), st.mail.forward_open, false, Act::MailForwardToggle),
    ];
    if can_unsub {
        actions.push((g::UNSUBSCRIBE, tr("Unsubscribe"), false, true, Act::MailUnsubscribe(uid)));
    }
    let count = actions.len();
    for (idx, (glyph, lbl, active, warn, act)) in actions.into_iter().enumerate() {
        let pw = (ui.p.measure(lbl, 11.8, 600).ceil() + 44.0).min(bar.w);
        if pw < 30.0 {
            break;
        }
        let r = bar.cut_left(pw);
        let (bg, fg, ic) = if active {
            (c.accent, c.on_accent, c.on_accent)
        } else if warn {
            (c.bad.alpha(if c.dark { 0.15 } else { 0.09 }), c.bad, c.bad)
        } else {
            (c.card, c.text, c.accent)
        };
        ui.p.fill(r, 17.0, bg);
        let mut inner = r.inset(9.0, 0.0);
        ui.p.icon(glyph, inner.cut_left(14.0), 13.5, ic);
        inner.cut_left(5.0);
        ui.text(lbl, inner, 11.8, 600, fg);
        let sp = ui.spot(r, lbl, 17.0, act);
        if active {
            sp.role = Role::Toggle(true);
        }
        sp.tip = Some(lbl.into());
        if idx + 1 < count {
            bar.cut_left(6.0);
        }
    }

    let h = reader_body_height(ui, st, uid, &msg, a.w);
    ui.out.body = Some((a, h.max(a.h)));
}

fn draw_rich_body(ui: &mut Ui, uid: u32, rich: &RichBody, msg: &Message, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.card(a);
    let mut inner = a.inset(12.0, 12.0);
    let w = inner.w;

    if !rich.blocks.is_empty() {
        for blk in &rich.blocks {
            match blk {
                MailBlock::Heading(t) => {
                    let h = ui.p.height(t, 15.0, 700, w).ceil() + 4.0;
                    let r = inner.cut_top(h);
                    if ui.p.sees(r) {
                        ui.p.text(t, r, lumo_compose::TextStyle { size: 15.0, weight: 700, align: lumo_compose::Align::Left, color: c.text, wrap: true });
                    }
                    inner.cut_top(6.0);
                }
                MailBlock::Paragraph(t) => {
                    let h = ui.p.height(t, 13.0, 400, w).ceil() + 4.0;
                    let r = inner.cut_top(h);
                    if ui.p.sees(r) {
                        ui.para(t, r, 13.0, c.text.alpha(0.94));
                    }
                    inner.cut_top(6.0);
                }
                MailBlock::InlineImage { cid, alt, pixels } => {
                    let ih = image_height_for(pixels.w, pixels.h, w);
                    let r = inner.cut_top(ih);
                    if ui.p.sees(r) {
                        let key = format!("cid:{cid}");
                        if st.mail_image(&key).is_some() {
                            ui.picture(&IconRef::MailImage(key), r);
                        } else {
                            ui.p.fill(r, 10.0, c.well);
                            ui.p.icon(g::PICTURE, rect(r.x, r.y + 12.0, r.w, 24.0), 20.0, c.faint);
                            let lbl = if alt.is_empty() { tr("Inline image") } else { alt.as_str() };
                            ui.center(lbl, rect(r.x + 8.0, r.y + 40.0, r.w - 16.0, 18.0), 11.5, 500, c.dim);
                        }
                    }
                    inner.cut_top(12.0);
                }
                MailBlock::RemoteImage { url, alt } => {
                    if let Some(bmp) = st.mail_image(url) {
                        let ih = image_height_for(bmp.w, bmp.h, w);
                        let r = inner.cut_top(ih);
                        if ui.p.sees(r) {
                            ui.picture(&IconRef::MailImage(url.clone()), r);
                        }
                        inner.cut_top(12.0);
                    } else {
                        let r = inner.cut_top(52.0);
                        if ui.p.sees(r) {
                            let loading = st.mail.loading_images.contains(url);
                            ui.p.fill(r, 11.0, c.well);
                            ui.p.stroke(r, 11.0, 1.0, c.line);
                            let mut row = r.inset(12.0, 0.0);
                            ui.p.icon(if loading { g::PICTURE } else { g::EYE }, row.cut_left(22.0), 17.5, c.accent);
                            row.cut_left(10.0);
                            let title = if loading {
                                tr("Loading image…")
                            } else if !alt.is_empty() {
                                alt.as_str()
                            } else {
                                tr("Load remote image")
                            };
                            ui.text(title, rect(row.x, row.y + 8.0, row.w, 18.0), 12.5, 600, c.text);
                            ui.text(if loading { tr("Fetching…") } else { tr("Click to load image") }, rect(row.x, row.y + 27.0, row.w, 15.0), 11.0, 500, c.dim);
                            if !loading {
                                ui.spot(r, title, 11.0, Act::MailLoadImage(uid, url.clone()));
                            }
                        }
                        inner.cut_top(10.0);
                    }
                }
            }
        }
    } else {
        let text = if !rich.text.trim().is_empty() { rich.text.as_str() } else { msg.snippet.as_str() };
        let h = ui.p.height(text, 13.0, 400, w).ceil() + 6.0;
        ui.para(text, inner.cut_top(h), 13.0, c.text);
        inner.cut_top(6.0);
    }

    if !rich.links.is_empty() {
        inner.cut_top(8.0);
        ui.text(tr("Links"), inner.cut_top(20.0), 11.5, 700, c.faint);
        inner.cut_top(2.0);
        for link in rich.links.iter().take(8) {
            let r = inner.cut_top(34.0);
            inner.cut_top(4.0);
            ui.p.fill(r, 9.0, c.well);
            let mut lr = r.inset(10.0, 0.0);
            ui.p.icon(g::LINK, lr.cut_left(16.0), 14.0, c.accent);
            lr.cut_left(8.0);
            ui.p.icon(g::EXTERNAL, lr.cut_right(14.0), 12.5, c.faint);
            lr.cut_right(6.0);
            let lbl = if link.label.trim().is_empty() { link.url.as_str() } else { link.label.trim() };
            ui.text(lbl, lr, 12.2, 600, c.accent);
            ui.spot(r, lbl, 9.0, Act::Url(link.url.clone())).tip = Some(link.url.clone());
        }
    }

    if !rich.attachments.is_empty() {
        inner.cut_top(8.0);
        ui.text(tr("Attachments"), inner.cut_top(20.0), 11.5, 700, c.faint);
        inner.cut_top(2.0);
        for (name, len) in rich.attachments.iter().take(6) {
            let r = inner.cut_top(36.0);
            inner.cut_top(4.0);
            ui.p.fill(r, 9.0, c.well);
            let mut ar = r.inset(10.0, 0.0);
            ui.p.icon(g::PAPERCLIP, ar.cut_left(18.0), 15.0, c.dim);
            ar.cut_left(8.0);
            if *len > 0 {
                let sz = bytes(*len as u64);
                let sw = ui.p.measure(&sz, 11.5, 500) + 6.0;
                ui.right(&sz, ar.cut_right(sw), 11.5, 500, c.faint);
                ar.cut_right(6.0);
            }
            ui.text(name, ar, 12.5, 600, c.text);
        }
    }
    let _ = a.cut_top(0.0);
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();

    if let Some(uid) = st.mail.open_uid {
        let Some(msg) = st
            .mail
            .visible_messages()
            .into_iter()
            .find(|m| m.uid == uid)
            .or_else(|| st.mail.messages.iter().find(|m| m.uid == uid))
        else {
            return;
        };
        if let Some((id, rich)) = &st.mail.open_rich {
            if *id == uid {
                draw_rich_body(ui, uid, rich, msg, a);
                return;
            }
        }
        let has_body = st.mail.open_body.as_ref().is_some_and(|(id, body)| *id == uid && !body.trim().is_empty());
        let text = match &st.mail.open_body {
            Some((id, body)) if *id == uid && !body.trim().is_empty() => body.as_str(),
            _ if !msg.snippet.is_empty() => msg.snippet.as_str(),
            _ => tr("Loading message…"),
        };
        ui.card(rect(a.x, a.y, a.w, a.h));
        let mut inner = a.inset(12.0, 12.0);
        if !has_body {
            let wave_r = inner.cut_top(16.0);
            inner.cut_top(8.0);
            ui.wavy_progress("mail:reader:load", wave_r, -1.0, c.accent, c.track, true);
        }
        ui.para(text, inner, 13.0, c.text);
        return;
    }

    let blue = c.accent;
    let list = filtered_messages(st);
    if list.is_empty() {
        if st.mail.syncing || st.mail.folder_loading {
            let box_r = a.center((a.w - 48.0).min(240.0), 90.0);
            ui.p.icon(folder_glyph(st.mail.folder), rect(box_r.x, box_r.y, box_r.w, 26.0), 22.0, c.accent);
            ui.center(tr("Checking for mail…"), rect(box_r.x, box_r.y + 32.0, box_r.w, 20.0), 13.5, 700, c.text);
            let wave_r = rect(box_r.x + 12.0, box_r.y + 60.0, (box_r.w - 24.0).max(80.0), 16.0);
            ui.wavy_progress("mail:folder:sync", wave_r, -1.0, c.accent, c.track, true);
            return;
        }
        let (title, sub) = if st.mail.folder == MailFolder::Inbox && st.mail.unread_only {
            (tr("No unread mail"), tr("Everything has been read"))
        } else {
            match st.mail.folder {
                MailFolder::Inbox => (tr("Inbox is empty"), tr("Click refresh to check for new mail")),
                MailFolder::Starred => (tr("No starred mail"), tr("Star important messages to find them fast")),
                MailFolder::Sent => (tr("No sent mail"), ""),
                MailFolder::Archive => (tr("Archive is empty"), ""),
                MailFolder::Trash => (tr("Trash is empty"), ""),
            }
        };
        ui.empty(a, folder_glyph(st.mail.folder), title, sub);
        return;
    }
    let mut last_group = None;
    for m in list {
        let g = group_of(st, m.at);
        if last_group != Some(g) {
            let label = match g {
                0 => tr("Today"),
                1 => tr("Yesterday"),
                _ => tr("Earlier"),
            };
            ui.text(label, a.cut_top(GROUP_HEAD).inset(4.0, 0.0), 12.0, 700, c.dim);
            last_group = Some(g);
        }
        let row = a.cut_top(MSG_ROW).inset(0.0, 3.0);
        let selected = st.mail.selected.contains(&m.uid);
        if selected {
            ui.p.fill(row, 14.0, c.accent.alpha(0.18));
            ui.p.stroke(row, 14.0, 1.1, c.accent.alpha(0.45));
        } else if m.unread {
            ui.p.fill(row, 14.0, c.card);
        }
        // Full-card hover spot FIRST (100% edge-to-edge card highlight, zero cutout seam!),
        // nested circular Star & Delete buttons SECOND (`.rposition` routes button clicks cleanly).
        let row_act = if st.mail.selecting { Act::MailToggleSelect(m.uid) } else { Act::MailOpen(m.uid) };
        let s = ui.spot(row, &format!("{}: {}", m.from_name, m.subject), 14.0, row_act);
        if st.mail.selecting {
            s.role = Role::Toggle(selected);
        }

        let mut inner = row.inset(10.0, 6.0);
        let sender = if m.from_name.is_empty() { &m.from_email } else { &m.from_name };
        if st.mail.selecting {
            let chk_slot = inner.cut_left(30.0);
            let chk = chk_slot.center(22.0, 22.0);
            ui.out.sprites.push(Sprite {
                key: format!("mail:sel:{}", m.uid),
                r: chk,
                draw: Drawn::CheckDot { checked: selected, bg: if selected { c.accent } else { c.faint }, fg: c.on_accent },
                magnify: false,
                delay_ms: 0,
            });
            inner.cut_left(8.0);
        } else {
            let av = inner.cut_left(36.0).center(36.0, 36.0);
            let col = avatar_color(sender);
            ui.p.circle(av.cx(), av.cy(), 18.0, col);
            let initial: String = sender.chars().next().unwrap_or('M').to_uppercase().collect();
            ui.center(&initial, av, 14.5, 700, ink_on(col));
            if m.unread {
                ui.p.circle(av.right() - 2.0, av.y + 4.0, 4.2, blue);
            }
            inner.cut_left(10.0);
        }

        // Right column: timestamp on top, nested Star & Delete icon buttons below.
        let right_col = inner.cut_right(58.0);
        inner.cut_right(6.0);
        let time = format_time(st, m.at);
        ui.right(&time, rect(right_col.x, right_col.y + 1.0, right_col.w, 16.0), 11.0, if m.unread { 700 } else { 500 }, if m.unread { blue } else { c.faint });
        let del_r = rect(right_col.right() - 24.0, right_col.bottom() - 25.0, 24.0, 24.0);
        let star_r = rect(del_r.x - 26.0, right_col.bottom() - 25.0, 24.0, 24.0);
        ui.p.icon(if m.starred { g::STAR_FILLED } else { g::STAR }, star_r, 14.5, if m.starred { c.warn } else { c.faint });
        ui.spot(star_r, tr("Star"), 12.0, Act::MailStar(m.uid)).role = Role::Toggle(m.starred);
        ui.p.icon(g::DELETE, del_r, 14.0, c.faint);
        ui.spot(del_r, tr("Delete"), 12.0, Act::MailDelete(m.uid)).tip = Some(tr("Delete").into());

        ui.text(sender, rect(inner.x, inner.y + 1.0, inner.w, 19.0), 13.5, if m.unread { 700 } else { 600 }, c.text);
        let subj = if m.subject.is_empty() { tr("(No subject)") } else { &m.subject };
        ui.text(subj, rect(inner.x, inner.y + 20.0, inner.w, 16.5), 12.5, if m.unread { 600 } else { 500 }, if m.unread { c.text.alpha(0.92) } else { c.dim });
        if !m.snippet.is_empty() {
            ui.text(&m.snippet, rect(inner.x, inner.y + 37.0, inner.w, 15.0), 11.5, 500, c.faint);
        }
    }
}
