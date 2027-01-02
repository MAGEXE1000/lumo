//! Notification Center + Compact Monthly Calendar panel (morphed from Pill 4 `Island::Clock`).
//! Features full-card stacked group deploy (`play::stack_deploy` / `play::stack_collapse`),
//! full-height expansion (hiding Calendar while a stack is expanded), 1-click group dismiss,
//! GPU MoonFill DND toggle, and GPU Thanos pixel-dust vanish.
use super::home::ago;
use crate::state::*;
use crate::ui::*;
use lumo_core::color::Color;
use lumo_core::date::Date;
use lumo_core::i18n::{long_date, month_year, tr, weekday_short};
use lumo_core::{rect, Rect};
use lumo_platform::notify::Note;

const W: f32 = 414.0;
const PAD: f32 = 16.0;
const NOTE_CARD_H: f32 = 76.0;
const STACK_PEEK: f32 = 8.0;
const STACK_HEAD_H: f32 = 28.0;
const NOTE_GAP: f32 = 8.0;

struct NoteGroup<'a> {
    key: String,
    head: &'a Note,
    items: Vec<&'a Note>,
}

fn grouped_notes(st: &State) -> Vec<NoteGroup<'_>> {
    let mut groups: Vec<NoteGroup<'_>> = Vec::new();
    for n in st.visible_notifs() {
        let key = State::note_group_key(n);
        if let Some(g) = groups.iter_mut().find(|g| g.key == key) {
            g.items.push(n);
        } else {
            groups.push(NoteGroup { key, head: n, items: vec![n] });
        }
    }
    groups
}

fn group_height(st: &State, grp: &NoteGroup<'_>) -> f32 {
    let expanded = grp.items.len() > 1 && st.expanded_note_groups.contains(&grp.key);
    if expanded {
        STACK_HEAD_H + 4.0 + grp.items.len() as f32 * (NOTE_CARD_H + NOTE_GAP) + 2.0
    } else {
        NOTE_CARD_H + if grp.items.len() > 1 { STACK_PEEK } else { 0.0 } + NOTE_GAP
    }
}

fn groups_total_height(st: &State) -> f32 {
    grouped_notes(st).iter().map(|g| group_height(st, g)).sum::<f32>() + 4.0
}

fn any_stack_expanded(st: &State) -> bool {
    !st.expanded_note_groups.is_empty() && grouped_notes(st).iter().any(|g| g.items.len() > 1 && st.expanded_note_groups.contains(&g.key))
}

fn weeks(st: &State) -> usize {
    let first = Date::new(st.day.y, st.day.m, 1);
    let start = first.week_start(st.cfg.general.week_starts_monday);
    ((first.days() - start.days()) as usize + first.month_len() as usize).div_ceil(7)
}

fn cal_height(st: &State) -> f32 {
    if any_stack_expanded(st) {
        return 0.0;
    }
    12.0 + 30.0 + 20.0 + weeks(st) as f32 * 32.0 + 10.0
}

fn list_height(st: &State) -> f32 {
    if st.visible_notif_count() == 0 {
        92.0
    } else if any_stack_expanded(st) {
        groups_total_height(st).clamp(320.0, 560.0)
    } else {
        groups_total_height(st).clamp(96.0, 266.0)
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let cal_h = cal_height(st);
    let cal_block = if cal_h > 0.0 { 12.0 + cal_h } else { 0.0 };
    let h = PAD + 44.0 + 12.0 + list_height(st) + cal_block + PAD;
    (W, h.min(ctx.h - 28.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    // Clean 2-icon header: `[Trash (Clear all)]` + `[Moon (DND)]`.
    let mut head = a.cut_top(44.0);
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);

    let dnd = st.cfg.alerts.do_not_disturb;
    let dnd_r = head.cut_right(32.0).center(30.0, 30.0);
    ui.moon_toggle("notif:dnd", dnd_r, dnd, 28.0, c.dim, c.accent);
    let ds = ui.spot(dnd_r, tr("Do not disturb"), 15.0, Act::Set(std::rc::Rc::new(|cfg| cfg.alerts.do_not_disturb ^= true)));
    ds.role = Role::Toggle(dnd);
    ds.tip = Some(tr("Do not disturb").into());
    head.cut_right(6.0);

    let visible_n = st.visible_notif_count();
    let clear_r = head.cut_right(32.0).center(30.0, 30.0);
    let has_notes = visible_n > 0;
    ui.p.icon(g::DELETE, clear_r, 17.5, if has_notes { c.dim } else { c.faint.alpha(0.40) });
    if has_notes {
        ui.spot(clear_r, tr("Clear all"), 15.0, Act::NotesClear).tip = Some(tr("Clear all").into());
    }
    head.cut_right(8.0);

    let today_title = lumo_core::i18n::capital(&long_date(st.today()));
    let count_sub = if visible_n == 0 {
        tr("No notifications").to_string()
    } else {
        lumo_core::i18n::plural(visible_n as u64, "notification", "notifications")
    };
    ui.enter_heading("notif:hdr:title", &today_title, rect(head.x, head.y + 2.0, head.w, 22.0), 16.5, 700, c.text, lumo_compose::Align::Left);
    ui.enter_text_line("notif:hdr:sub", &count_sub, rect(head.x, head.y + 24.0, head.w, 18.0), 12.5, 500, c.dim, lumo_compose::Align::Left, 1);

    // Hide Calendar smoothly when any notification stack is expanded so alerts get full panel height!
    let cal_h = cal_height(st);
    if cal_h > 0.0 {
        let cal_r = a.cut_bottom(cal_h);
        ui.section_break(a.bottom() - 6.0);
        a.cut_bottom(12.0);
        draw_calendar_card(ui, cal_r);
    }

    if visible_n == 0 && st.notes_denied {
        ui.empty(rect(a.x, a.y, a.w, a.h - 32.0), g::BELL, tr("Windows is not sharing notifications"), tr("Allow access in Windows settings"));
        ui.button(rect(a.cx() - 80.0, a.bottom() - 32.0, 160.0, 30.0), None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-notifications".into()));
    } else if visible_n == 0 {
        ui.out.body = Some((a, a.h));
    } else {
        ui.out.body = Some((a, groups_total_height(st).max(a.h)));
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_note_sprite(
    ui: &mut Ui,
    key: String,
    group_key: &str,
    sprite_r: Rect,
    n: &Note,
    count: usize,
    vanish_order: u16,
    stack_order: Option<usize>,
) {
    let (st, c) = (ui.st, ui.c);
    let rad = c.card_radius.clamp(16.0, 20.0);
    let sender_key = st.sender(n);
    let app_bmp = (!sender_key.is_empty()).then(|| st.icon(&sender_key)).flatten();
    let messaging = lumo_core::toast::is_messaging_app(&n.aumid, &n.app);
    let face = n.face.as_ref().and_then(|f| Some((st.icon(&format!("{}{}", crate::icons::FACE, f.path))?, f.round)));
    let (avatar, app_badge, avatar_round, avatar_is_photo) = match face {
        Some((b, round)) => (Some(b), app_bmp, round || messaging, true),
        None => (app_bmp, None, false, false),
    };
    let raw_ago = ago(st, n.at);
    let when = if raw_ago == tr("now") { raw_ago } else { tr("{} ago").replace("{}", &raw_ago) };
    let body_txt = if n.body.is_empty() { n.app.clone() } else { n.body.replace('\n', " ") };
    let tint = st.sender_color(n);

    if stack_order.is_some() {
        ui.notify_stack_card_sprite(
            key,
            group_key,
            sprite_r,
            &n.app,
            &n.title,
            body_txt,
            when,
            count,
            tint,
            avatar,
            app_badge,
            avatar_round,
            avatar_is_photo,
            rad,
            vanish_order,
            stack_order,
        );
    } else {
        ui.notify_card_sprite(
            key,
            group_key,
            sprite_r,
            &n.app,
            &n.title,
            body_txt,
            when,
            count,
            tint,
            avatar,
            app_badge,
            avatar_round,
            avatar_is_photo,
            rad,
            vanish_order,
        );
    }
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    if st.visible_notif_count() == 0 {
        ui.empty(a, g::BELL, tr("No notifications"), tr("Enjoy the quiet"));
        return;
    }
    let groups = grouped_notes(st);
    let rad = c.card_radius.clamp(16.0, 20.0);
    let mut vanish_seq: u16 = 0;

    for grp in groups {
        let count = grp.items.len();
        let expanded = count > 1 && st.expanded_note_groups.contains(&grp.key);

        if expanded {
            let mut sh = a.cut_top(STACK_HEAD_H);
            a.cut_top(4.0);
            let hdr_r = sh;
            let hdr_spot = ui.spot(hdr_r, tr("Show less"), 10.0, Act::ToggleNoteGroup(grp.key.clone()));
            hdr_spot.glow = Some(10.0);

            let col_lbl = tr("Show less");
            let cw = ui.p.measure(col_lbl, 11.2, 600).ceil() + 42.0;
            let pill = sh.cut_right(cw).center(cw, 22.0);
            ui.p.fill(pill, 11.0, c.card);
            let mut pi = pill.inset(8.0, 0.0);
            ui.p.icon(g::UP, pi.cut_left(14.0), 12.0, c.dim);
            pi.cut_left(4.0);
            ui.text(col_lbl, pi, 11.2, 600, c.dim);
            sh.cut_right(6.0);

            let app_lbl = format!("{} · {}", grp.head.app, count);
            ui.text(&app_lbl, sh.inset(4.0, 0.0), 12.2, 700, c.dim);

            for (child_idx, n) in grp.items.iter().enumerate() {
                let slot = a.cut_top(NOTE_CARD_H + NOTE_GAP);
                let card = rect(slot.x, slot.y, slot.w, NOTE_CARD_H);
                emit_note_sprite(ui, format!("notif:item:{}", n.id), &grp.key, card, n, 1, vanish_seq, Some(child_idx));
                vanish_seq = vanish_seq.saturating_add(1);

                // Full-card click FIRST, nested `×` dismiss SECOND (`.rposition` routes `×` cleanly on 1st click!).
                ui.spot(card, &format!("{}: {}. {}", n.app, n.title, n.body), rad, Act::NoteOpen(n.id));
                let dismiss_r = rect(card.right() - 32.0, card.y + 8.0, 24.0, 24.0);
                ui.spot(dismiss_r, tr("Dismiss"), 12.0, Act::NoteDismiss(n.id)).tip = Some(tr("Dismiss").into());
            }
            a.cut_top(2.0);
        } else {
            let n = grp.head;
            let card_total_h = NOTE_CARD_H + if count > 1 { STACK_PEEK } else { 0.0 };
            let slot = a.cut_top(card_total_h + NOTE_GAP);
            let sprite_r = rect(slot.x, slot.y, slot.w, card_total_h);
            let card = rect(slot.x, slot.y, slot.w, NOTE_CARD_H);
            let key = if count > 1 { format!("notif:{}", grp.key) } else { format!("notif:item:{}", n.id) };

            emit_note_sprite(ui, key, &grp.key, sprite_r, n, count, vanish_seq, None);
            vanish_seq = vanish_seq.saturating_add(1);

            // Collapsed multi-item stack: clicking card expands stack; clicking `×` dismisses the ENTIRE stack in 1 click!
            let card_act = if count > 1 { Act::ToggleNoteGroup(grp.key.clone()) } else { Act::NoteOpen(n.id) };
            let dismiss_act = if count > 1 { Act::NoteDismissGroup(grp.key.clone()) } else { Act::NoteDismiss(n.id) };
            ui.spot(card, &format!("{}: {}. {}", n.app, n.title, n.body), rad, card_act);
            let dismiss_r = rect(card.right() - 32.0, card.y + 8.0, 24.0, 24.0);
            ui.spot(dismiss_r, tr("Dismiss"), 12.0, dismiss_act).tip = Some(tr("Dismiss").into());
        }
    }
}

fn draw_calendar_card(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.card(r);
    let mut a = r.inset(14.0, 11.0);
    let monday = st.cfg.general.week_starts_monday;
    let today = st.today();

    let mut head = a.cut_top(28.0);
    ui.icon_button(head.cut_right(28.0).center(26.0, 26.0), g::RIGHT, tr("Later"), Act::Day(st.day.add_months(1)));
    ui.icon_button(head.cut_right(28.0).center(26.0, 26.0), g::LEFT, tr("Earlier"), Act::Day(st.day.add_months(-1)));
    if st.day != today {
        let tw = ui.p.measure(tr("Today"), 11.5, 600) + 16.0;
        ui.button(head.cut_right(tw).center(tw, 24.0), None, tr("Today"), Kind::Normal, Act::Day(today));
        head.cut_right(4.0);
    }
    ui.text(&month_year(st.day), head, 14.5, 700, c.text);
    a.cut_top(2.0);

    let first = Date::new(st.day.y, st.day.m, 1).week_start(monday);
    for (i, cell) in a.cut_top(20.0).columns(7, 2.0).into_iter().enumerate() {
        ui.center(weekday_short(first.add(i as i64).weekday()).trim_end_matches('.'), cell, 11.0, 600, c.faint);
    }
    for week in 0..weeks(st) {
        for (i, cell) in a.cut_top(32.0).columns(7, 2.0).into_iter().enumerate() {
            let d = first.add((week * 7 + i) as i64);
            let is_today = d == today;
            let on = d == st.day;
            let q = cell.center(28.0, 28.0);
            let today_bg = if c.dark { Color::WHITE } else { lumo_core::color::rgb(0x141418) };
            let today_fg = if c.dark { lumo_core::color::rgb(0x0a0a0c) } else { Color::WHITE };
            if is_today {
                ui.p.fill(q, 9.5, today_bg);
            } else if on {
                ui.p.fill(q, 9.5, c.accent.alpha(0.24));
                ui.p.stroke(q, 9.5, 1.4, c.accent);
            }
            let col = if is_today {
                today_fg
            } else if d.m != st.day.m {
                c.faint
            } else {
                c.text
            };
            ui.center(&d.d.to_string(), rect(q.x, q.y - 1.0, q.w, q.h - 2.0), 12.5, if is_today || on { 700 } else { 500 }, col);
            if !st.agenda(d).is_empty() {
                ui.p.circle(q.cx(), q.bottom() - 2.0, 1.5, if is_today { today_fg } else { c.accent });
            }
            ui.spot(q, &long_date(d), 14.0, Act::Day(d)).role = Role::Radio(on);
        }
    }
}
