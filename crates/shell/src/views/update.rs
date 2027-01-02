//! App update sheet (`What::Update`) and dismiss-once post-update What's New (`What::Changelog`).
use super::welcome::mark;
use crate::state::*;
use crate::ui::*;
use lumo_compose::painter::Shared;
use lumo_core::i18n::tr;
use lumo_core::release::{Note, Version};
use lumo_core::{rect, Rect};

const W: f32 = 440.0;
const PAD: f32 = 22.0;
const HEAD: f32 = 46.0;
const FOOT: f32 = 44.0;
/// The notes scroll when there are more than fit in here.
const NOTES: f32 = 280.0;

/// Each note with its place in a column of this width, and the height of them all.
fn places<'a>(sh: &Shared, notes: &'a [Note], w: f32) -> (Vec<(&'a Note, Rect)>, f32) {
    let mut y = 0.0;
    let list = notes.iter().enumerate().map(|(i, n)| {
        let (text, x, size, weight, gap) = match n {
            Note::Head(t) => (t, 0.0, 12.5, 600, if i > 0 { 12.0 } else { 0.0 }),
            Note::Item(t) => (t, 16.0, 13.0, 400, 7.0),
            Note::Text(t) => (t, 0.0, 13.0, 400, 7.0),
        };
        let h = sh.measure(text, size, weight, Some(w - x)).1.ceil();
        y += if i > 0 { gap } else { 0.0 };
        let at = rect(x, y, w - x, h);
        y += h;
        (n, at)
    });
    (list.collect(), y)
}

/// Room for what went wrong, if something did.
fn trouble(st: &State, sh: &Shared) -> f32 {
    match &st.update.stage {
        Stage::Failed(e) => 16.0 + sh.measure(e, 12.5, 400, Some(W - 2.0 * PAD)).1.ceil().min(68.0),
        _ => 0.0,
    }
}

pub fn size(st: &State, sh: &Shared, ctx: Ctx) -> (f32, f32) {
    let notes = st.update.release.as_ref().map_or(0.0, |r| places(sh, &r.notes, W - 2.0 * PAD).1);
    let notes = if notes > 0.0 { notes.min(NOTES) + 16.0 } else { 0.0 };
    (W, (PAD + HEAD + notes + trouble(st, sh) + 18.0 + FOOT + PAD - 4.0).min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let u = &st.update;
    ui.out.entrance = Some(Entrance::card(0));
    let mut a = ui.p.area().inset(PAD, PAD);
    a.h += 4.0;
    let mut head = a.cut_top(HEAD);
    ui.icon_button(rect(head.right() - 26.0, head.y - 4.0, 30.0, 30.0), g::CLOSE, tr("Close"), Act::Close);
    head.cut_right(34.0);
    mark(ui, head.cut_left(40.0).center(38.0, 38.0));
    head.cut_left(14.0);
    let own = Version::own();
    let newer = u.newer().is_some();
    let shown = u.release.as_ref().map_or(own, |r| r.version);
    ui.text(&format!("{} {shown}", lumo_core::APP), rect(head.x, head.y + 1.0, head.w, 25.0), 19.0, 600, c.text);
    let sub = match (&u.stage, newer) {
        (_, true) => tr("You have {}").replace("{}", &own.to_string()),
        (Stage::Looking, _) => tr("Looking for a new version…").into(),
        _ => tr("This is the newest version").into(),
    };
    ui.text(&sub, rect(head.x, head.y + 26.0, head.w, 18.0), 12.5, 400, c.dim);

    let mut foot = a.cut_bottom(FOOT);
    a.cut_bottom(18.0);
    if let Stage::Failed(e) = &u.stage {
        let r = a.cut_bottom(trouble(st, ui.p.shared()));
        ui.para(e, rect(r.x, r.y + 16.0, r.w, r.h - 16.0), 12.5, c.bad);
    }
    if let Some(r) = &u.release {
        a.cut_top(16.0);
        let h = places(ui.p.shared(), &r.notes, a.w).1;
        if h > 0.0 {
            ui.out.body = Some((a, h));
        }
        if !u.busy() {
            let label = tr("All changes");
            let w = ui.p.measure(label, 13.0, 600) + 26.0;
            foot.x -= 13.0;
            foot.w += 13.0;
            ui.button(foot.cut_left(w), None, label, Kind::Quiet, Act::Url(r.page.clone()));
        }
    }
    let part = match u.stage {
        Stage::Looking => Some((-1.0, tr("Looking for a new version…"), true, c.accent)),
        Stage::Fetching(v) => Some((v, tr("Fetching the new version"), true, c.accent)),
        Stage::Ready => Some((-1.0, tr("Starting it"), true, c.good)),
        _ => None,
    };
    if let Some((v, label, moving, col)) = part {
        let mut r = foot;
        let mut top = r.cut_top(20.0);
        if v >= 0.0 {
            let pct = super::bar::percent(v.clamp(0.0, 1.0));
            let pw = ui.p.measure(&pct, 12.5, 700) + 4.0;
            ui.right(&pct, top.cut_right(pw), 12.5, 700, c.text);
        }
        ui.text(label, top, 12.5, 600, c.text);
        let wave_r = rect(r.x, r.y + 4.0, r.w, 16.0);
        ui.wavy_progress("update:fetch:wave", wave_r, v, col, c.track, moving);
        ui.spot(foot, label, 12.0, Act::None).glow = None;
        return;
    }
    let mut last = |label: &str, kind, act| {
        let w = (ui.p.measure(label, 13.0, 600) + 36.0).max(92.0);
        ui.button(foot.cut_right(w), None, label, kind, act);
        foot.cut_right(6.0);
    };
    if newer {
        last(if matches!(u.stage, Stage::Failed(_)) { tr("Try again") } else { tr("Update now") }, Kind::Primary, Act::Update);
        last(tr("Not now"), Kind::Quiet, Act::Close);
    } else {
        last(tr("Close"), Kind::Normal, Act::Close);
    }
}

fn draw_notes_list(ui: &mut Ui, notes: &[Note]) {
    let c = ui.c;
    let w = ui.p.area().w;
    for (n, at) in places(ui.p.shared(), notes, w).0 {
        match n {
            Note::Head(t) => ui.text(t, at, 12.5, 600, c.dim),
            Note::Text(t) => drop(ui.para(t, at, 13.0, c.text)),
            Note::Item(t) => {
                ui.p.circle(5.0, at.y + 9.0, 2.2, c.accent);
                ui.para(t, at, 13.0, c.text);
            }
        }
    }
}

pub fn body(ui: &mut Ui) {
    let Some(r) = &ui.st.update.release else { return };
    draw_notes_list(ui, &r.notes);
}

// ---------------------------------------------------------------------------
// Dismiss-Once Post-Update Changelog (`What::Changelog`)
// ---------------------------------------------------------------------------

pub fn changelog_size(st: &State, sh: &Shared, ctx: Ctx) -> (f32, f32) {
    let notes_h = if st.changelog_notes.is_empty() {
        48.0
    } else {
        places(sh, &st.changelog_notes, W - 2.0 * PAD).1.min(NOTES) + 16.0
    };
    (W.min(ctx.w - 24.0), (PAD + HEAD + notes_h + 18.0 + FOOT + PAD).min(ctx.h - 24.0))
}

pub fn draw_changelog(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    let mut head = a.cut_top(HEAD);
    ui.icon_button(rect(head.right() - 28.0, head.y, 30.0, 30.0), g::CLOSE, tr("Close"), Act::ChangelogDismiss);
    head.cut_right(36.0);

    let badge = head.cut_left(40.0).center(38.0, 38.0);
    ui.p.circle(badge.cx(), badge.cy(), 19.0, c.accent.alpha(0.18));
    ui.p.icon(g::ROCKET, badge, 19.0, c.accent);
    head.cut_left(12.0);

    let title = tr("What's New in Lumo {}").replace("{}", &st.changelog_version.to_string());
    ui.enter_heading("chg:hdr:title", &title, rect(head.x, head.y + 2.0, head.w, 24.0), 17.5, 700, c.text, lumo_compose::Align::Left);
    ui.enter_text_line("chg:hdr:sub", tr("Updated automatically"), rect(head.x, head.y + 26.0, head.w, 17.0), 12.0, 500, c.dim, lumo_compose::Align::Left, 1);

    let mut foot = a.cut_bottom(FOOT);
    a.cut_bottom(18.0);
    let ok_lbl = tr("Got it");
    let ok_w = (ui.p.measure(ok_lbl, 13.0, 700).ceil() + 40.0).max(108.0);
    ui.button(foot.cut_right(ok_w), None, ok_lbl, Kind::Primary, Act::ChangelogDismiss);

    a.cut_top(14.0);
    if st.changelog_notes.is_empty() {
        ui.para(tr("Lumo is up to date with the latest improvements and fixes."), a, 13.0, c.dim);
    } else {
        let h = places(ui.p.shared(), &st.changelog_notes, a.w).1;
        ui.out.body = Some((a, h.max(a.h)));
    }
}

pub fn changelog_body(ui: &mut Ui) {
    if ui.st.changelog_notes.is_empty() {
        return;
    }
    draw_notes_list(ui, &ui.st.changelog_notes);
}
