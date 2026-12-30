//! What was copied: the list under Win+V with a closer look at what is selected, and the card of a
//! screenshot that was just taken.
use super::home::ago;
use crate::icons::BIG;
use crate::state::*;
use crate::ui::*;
use smooth_compose::{Align, TextStyle};
use smooth_core::color::Color;
use smooth_core::i18n::{plural, tr};
use smooth_core::stash::{Sort, StashItem, StashKind};
use smooth_core::{rect, Rect};
use smooth_platform::clipboard::{HistoryItem, HistoryKind};

const PAD: f32 = 18.0;
const TOP: f32 = 44.0;
const LIST: f32 = 440.0;
const ROW: f32 = 56.0;
const HEAD: f32 = 28.0;
/// Pictures stand 3-across in the consistent left Body deck so switching any two tabs keeps
/// identical `Body` geometry and glides smoothly via `play::swipe_deck_transition`.
pub const COLS: usize = 3;
const CELL: f32 = 138.0;
/// How many rows Page Up and Page Down go.
pub const PAGE: usize = 6;

pub fn size(ctx: Ctx) -> (f32, f32) {
    (800.0f32.min(ctx.w - 24.0), (PAD + TOP + 12.0 + LIST + 12.0 + 20.0 + PAD).min(ctx.h - 24.0))
}
fn grid(st: &State) -> bool {
    st.sort == Sort::Pictures
}

fn use_history(st: &State) -> bool {
    st.clips.is_empty() && !st.clip_history.items.is_empty()
}

fn filtered_history(st: &State) -> Vec<&HistoryItem> {
    let q = st.draft(Field::Clips).trim().to_ascii_lowercase();
    let mut items: Vec<&HistoryItem> = st
        .clip_history
        .items
        .iter()
        .filter(|i| match st.sort {
            Sort::All => true,
            Sort::Pictures => matches!(i.kind, HistoryKind::Image { .. }),
            Sort::Texts => matches!(i.kind, HistoryKind::Text { .. } | HistoryKind::Url { .. } | HistoryKind::Color { .. }),
            Sort::Files => matches!(i.kind, HistoryKind::Files { .. }),
        })
        .filter(|i| {
            if q.is_empty() {
                return true;
            }
            match &i.kind {
                HistoryKind::Text { text } => text.to_ascii_lowercase().contains(&q),
                HistoryKind::Url { url } => url.to_ascii_lowercase().contains(&q),
                HistoryKind::Color { hex, raw } => hex.to_ascii_lowercase().contains(&q) || raw.to_ascii_lowercase().contains(&q),
                HistoryKind::Image { path, .. } => path.to_ascii_lowercase().contains(&q),
                HistoryKind::Files { paths } => paths.iter().any(|p| p.to_ascii_lowercase().contains(&q)),
            }
        })
        .collect();
    items.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.at.cmp(&a.at)));
    items
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));
    let mut top = a.cut_top(TOP);
    let sorts: Vec<_> = Sort::ALL.iter().map(|s| (sort_name(*s).to_string(), *s == st.sort, Act::Sort(*s))).collect();
    let w: f32 = sorts.iter().map(|s| ui.p.measure(&s.0, 12.5, 600) + 26.0).fold(0.0, f32::max) * sorts.len() as f32;
    ui.segments(top.cut_right(w.min(top.w * 0.55)), &sorts);
    top.cut_right(10.0);

    let from_hist = use_history(st);
    let hist = if from_hist { filtered_history(st) } else { vec![] };
    let total_len = if from_hist { hist.len() } else { st.clips.len() };

    // Selection Box multi-select toggle (matching Mail's exact UX, replacing the old Trashcan button!).
    let sel_btn = top.cut_left(TOP);
    top.cut_left(10.0);
    let sel_on = st.clips_selecting;
    ui.p.fill(sel_btn, 14.0, if sel_on { c.accent } else { c.well });
    ui.p.icon(
        if sel_on { g::CHECK_SQUARE } else { g::SQUARE },
        sel_btn,
        17.0,
        if sel_on {
            c.on_accent
        } else if total_len > 0 {
            c.text
        } else {
            c.faint
        },
    );
    let ss = ui.spot(sel_btn, tr("Select"), 14.0, Act::ClipsToggleSelectMode);
    ss.role = Role::Toggle(sel_on);
    ss.tip = Some(tr("Select").into());

    ui.field(top, Field::Clips, tr("Search what you copied"), Some(g::SEARCH), 15.0);
    a.cut_top(12.0);

    // Multi-select action bar (Select all / Deselect all + selected count + Delete selected).
    if st.clips_selecting {
        let sel_bar = a.cut_top(38.0);
        a.cut_top(8.0);
        ui.p.fill(sel_bar, 12.0, c.card);
        let mut sb = sel_bar.inset(10.0, 0.0);
        let n_sel = st.clips_selected.len();

        let del_lbl = if n_sel > 0 { format!("{} ({n_sel})", tr("Delete")) } else { tr("Delete").to_string() };
        let dw = (ui.p.measure(&del_lbl, 11.8, 700).ceil() + 26.0).min(132.0);
        let del_r = sb.cut_right(dw).center(dw, 26.0);
        ui.p.fill(del_r, 13.0, if n_sel > 0 { c.bad } else { c.track });
        ui.center(&del_lbl, del_r, 11.8, 700, if n_sel > 0 { ink_on(c.bad) } else { c.faint });
        if n_sel > 0 {
            ui.spot(del_r, &del_lbl, 13.0, Act::ClipsDeleteSelected);
        }
        sb.cut_right(8.0);

        let all_sel = total_len > 0 && n_sel >= total_len;
        let sa_lbl = if all_sel { tr("Deselect all") } else { tr("Select all") };
        let saw = ui.p.measure(sa_lbl, 11.5, 600).ceil() + 22.0;
        let sa_r = sb.cut_right(saw).center(saw, 26.0);
        ui.p.fill(sa_r, 13.0, c.track);
        ui.center(sa_lbl, sa_r, 11.5, 600, c.text);
        ui.spot(sa_r, sa_lbl, 13.0, Act::ClipsSelectAll);
        sb.cut_right(8.0);

        let count_lbl = tr("{} selected").replace("{}", &n_sel.to_string());
        ui.text(&count_lbl, sb, 12.2, 700, c.accent);
    }

    let mut foot = a.cut_bottom(20.0);
    a.cut_bottom(12.0);
    let n = plural(total_len as u64, "item", "items");
    let w = ui.p.measure(&n, 11.5, 400) + 4.0;
    ui.right(&n, foot.cut_right(w), 11.5, 400, c.faint);
    for (key, what) in [("Enter", tr("Paste")), ("Ctrl + Enter", tr("Only copy")), ("Ctrl + P", tr("Keep")), ("Del", tr("Delete")), ("Esc", tr("Close"))] {
        let k = foot.cut_left(ui.p.measure(key, 11.0, 600) + 12.0);
        ui.p.fill(k, 6.0, c.track);
        ui.center(key, k, 11.0, 600, c.dim);
        foot.cut_left(7.0);
        let w = ui.p.measure(what, 11.5, 400) + 18.0;
        ui.text(what, foot.cut_left(w), 11.5, 400, c.faint);
    }

    // Keep identical two-column `Body` + right preview geometry across ALL 4 tabs (`All`, `Pictures`,
    // `Texts`, `Files`, empty or populated) so switching tabs ALWAYS glides via `play::swipe_deck_transition`.
    let side = a.cut_right(a.w * 0.42);
    a.cut_right(14.0);

    let content_h = if total_len == 0 {
        a.h
    } else if grid(st) {
        (total_len.div_ceil(COLS) as f32 * CELL + 4.0).max(a.h)
    } else if from_hist {
        let hpins = hist.iter().take_while(|i| i.pinned).count();
        (hist.len() as f32 * ROW + if hpins > 0 { HEAD * if hpins < hist.len() { 2.0 } else { 1.0 } } else { 0.0 }).max(a.h)
    } else {
        let pins = pins(st);
        (st.clips.len() as f32 * ROW + if pins > 0 { HEAD * if pins < st.clips.len() { 2.0 } else { 1.0 } } else { 0.0 }).max(a.h)
    };
    ui.out.body = Some((a, content_h));

    if total_len == 0 {
        ui.card(side);
        ui.p.icon(g::CLIPBOARD, side, 34.0, c.faint.alpha(0.55));
        return;
    }
    if from_hist {
        if let Some(i) = hist.get(st.selected).or_else(|| hist.first()) {
            history_closer(ui, i, side);
        }
    } else if let Some(i) = st.clips.get(st.selected).or_else(|| st.clips.first()).and_then(|id| st.stash.get(*id)) {
        closer(ui, i, side);
    }
}

fn sort_name(s: Sort) -> &'static str {
    match s {
        Sort::All => tr("All"),
        Sort::Pictures => tr("Pictures"),
        Sort::Texts => tr("Texts"),
        Sort::Files => tr("Files"),
    }
}
/// How many of those in the list are kept for good; they come first.
fn pins(st: &State) -> usize {
    st.clips.iter().take_while(|id| st.stash.get(**id).is_some_and(|i| i.pinned)).count()
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let from_hist = use_history(st);
    let hist = if from_hist { filtered_history(st) } else { vec![] };
    let total_len = if from_hist { hist.len() } else { st.clips.len() };

    if total_len == 0 {
        if !st.draft(Field::Clips).trim().is_empty() {
            return ui.empty(a, g::SEARCH, tr("Nothing found"), st.draft(Field::Clips));
        }
        if !st.cfg.feeds.clipboard {
            ui.empty(rect(a.x, a.y, a.w, (a.h - 42.0).max(60.0)), g::CLIPBOARD, tr("What you copy is not remembered"), tr("You decide that in the settings, under Privacy"));
            ui.button(rect(a.cx() - 80.0, a.cy() + 26.0, 160.0, 32.0), None, tr("Open settings"), Kind::Normal, Act::Open(What::Settings(Page::Privacy)));
            return;
        }
        return ui.empty(a, g::CLIPBOARD, tr("Nothing here yet"), tr("What you copy waits here for you"));
    }

    if from_hist {
        if grid(st) {
            for (n, row_items) in hist.chunks(COLS).enumerate() {
                for (k, (i, r)) in row_items.iter().zip(a.cut_top(CELL).columns(COLS, 8.0)).enumerate() {
                    history_cell(ui, i, r, n * COLS + k);
                }
            }
            return;
        }
        let hpins = hist.iter().take_while(|i| i.pinned).count();
        for (n, i) in hist.iter().enumerate() {
            if hpins > 0 && (n == 0 || n == hpins) {
                ui.text(if n == 0 { tr("Kept") } else { tr("Recent") }, a.cut_top(HEAD).inset(6.0, 0.0), 12.0, 600, c.faint);
            }
            let r = a.cut_top(ROW);
            history_row(ui, i, r, n);
        }
        return;
    }

    if grid(st) {
        for (n, row) in st.clips.chunks(COLS).enumerate() {
            for (k, (id, r)) in row.iter().zip(a.cut_top(CELL).columns(COLS, 8.0)).enumerate() {
                if let Some(i) = st.stash.get(*id) {
                    cell(ui, i, r, n * COLS + k);
                }
            }
        }
        return;
    }
    let pins = pins(st);
    for (n, id) in st.clips.iter().enumerate() {
        if pins > 0 && (n == 0 || n == pins) {
            ui.text(if n == 0 { tr("Kept") } else { tr("Recent") }, a.cut_top(HEAD).inset(6.0, 0.0), 12.0, 600, c.faint);
        }
        let r = a.cut_top(ROW);
        if let Some(i) = st.stash.get(*id) {
            row(ui, i, r, n);
        }
    }
}

/// Emit subtle per-row Pin & Delete overlay sprites + spots right on top of a `Drawn::ClipCard`
/// inside the `48.0 DIP` reserved right column (zero hover seam, vanishes smoothly with the card).
fn emit_row_action_buttons(ui: &mut Ui, q: Rect, id: u64, pinned: bool, pin_act: Act) {
    let c = ui.c;
    let del_r = rect(q.right() - 30.0, q.cy() - 12.0, 24.0, 24.0);
    let pin_r = rect(del_r.x - 24.0, q.cy() - 12.0, 24.0, 24.0);
    let pin_lbl = if pinned { tr("Unpin") } else { tr("Keep") };

    ui.out.sprites.push(Sprite {
        key: format!("clip:pin:{id}"),
        r: pin_r,
        draw: Drawn::ToastBadge {
            icon: None,
            app_badge: None,
            glyph: if pinned { g::UNPIN } else { g::PIN },
            bg: Color::BLACK.alpha(0.0),
            fg: if pinned { c.accent } else { c.faint },
            ring: Color::BLACK.alpha(0.0),
            round: true,
            is_photo: false,
        },
        magnify: false,
        delay_ms: 0,
    });
    ui.spot(pin_r, pin_lbl, 12.0, pin_act).tip = Some(pin_lbl.into());

    ui.out.sprites.push(Sprite {
        key: format!("clip:del:{id}"),
        r: del_r,
        draw: Drawn::ToastBadge {
            icon: None,
            app_badge: None,
            glyph: g::DELETE,
            bg: Color::BLACK.alpha(0.0),
            fg: c.dim,
            ring: Color::BLACK.alpha(0.0),
            round: true,
            is_photo: false,
        },
        magnify: false,
        delay_ms: 0,
    });
    ui.spot(del_r, tr("Delete"), 12.0, Act::ClipsDelete(id)).tip = Some(tr("Delete").into());
}

/// Makes a place in the list behave: choose, paste, menu, drag.
fn choice(ui: &mut Ui, i: &StashItem, q: Rect, radius: f32, n: usize) {
    let on = !ui.st.clips_selecting && n == ui.st.selected;
    if on {
        ui.out.ring = Some((q, radius));
    }
    let label = format!("{}, {}", title(i), ago(ui.st, i.at));
    if ui.st.clips_selecting {
        let checked = ui.st.clips_selected.contains(&i.id);
        ui.spot(q, &label, radius, Act::ClipsToggleSelect(i.id)).role = Role::Toggle(checked);
        return;
    }
    let s = ui.spot(q, &label, radius, Act::Paste(i.id));
    s.role = Role::Radio(on);
    s.alt = Act::Open(What::Menu(Menu::Stash(i.id)));
    s.take = Some(i.id);
}

/// Trim long clipboard snippet previews to fit `max_w` cleanly with `…` so user-copied paragraphs
/// render crisply in single-line rows without triggering UI layout truncation warnings.
fn fit_preview(ui: &Ui, text: &str, max_w: f32, size: f32, weight: u16) -> String {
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

fn stash_glyph(i: &StashItem) -> char {
    match &i.kind {
        StashKind::Text(_) if i.link().is_some() => g::LINK,
        StashKind::Text(_) => g::TEXT,
        StashKind::Code { .. } => g::KEY,
        StashKind::Files(_) => g::FILE,
        StashKind::Image(_) => g::PICTURE,
    }
}

fn row(ui: &mut Ui, i: &StashItem, r: Rect, n: usize) {
    let st = ui.st;
    let q = r.inset(2.0, 2.5);
    let selecting = st.clips_selecting;
    let checked = st.clips_selected.contains(&i.id);
    let selected = !selecting && n == st.selected;
    let when = ago(st, i.at);
    let when_w = if when.is_empty() { 0.0 } else { ui.p.measure(&when, 11.0, 500).ceil() + 6.0 };
    let text_w = (q.w - 20.0 - if selecting { 28.0 } else { 0.0 } - 39.0 - if !selecting { 48.0 } else { 0.0 }).max(40.0);
    let title_w = (text_w - when_w - if i.pinned { 16.0 } else { 0.0 }).max(32.0);
    let shown_title = fit_preview(ui, &title(i), title_w, 13.0, 600);
    let raw_sub = about(i);
    let shown_sub = if raw_sub.is_empty() { String::new() } else { fit_preview(ui, &raw_sub, text_w, 11.5, 500) };
    let thumb = i.face().and_then(|p| st.icon(&format!("preview:{p}")));
    let swatch = i.color();

    ui.clip_card_sprite(
        format!("clip:{}", i.id),
        q,
        shown_title,
        shown_sub,
        when,
        stash_glyph(i),
        swatch,
        thumb,
        i.pinned,
        selected,
        selecting,
        checked,
        13.0,
        n as u16,
    );

    choice(ui, i, q, 13.0, n);
    if !selecting {
        emit_row_action_buttons(ui, q, i.id, i.pinned, Act::StashPin(i.id));
    }
}

fn cell(ui: &mut Ui, i: &StashItem, r: Rect, n: usize) {
    let (st, c) = (ui.st, ui.c);
    let q = rect(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 6.0);
    let checked = st.clips_selected.contains(&i.id);
    if st.clips_selecting && checked {
        ui.p.fill(q, 15.0, c.accent.alpha(0.18));
        ui.p.stroke(q, 15.0, 1.4, c.accent);
    }
    choice(ui, i, q, 15.0, n);
    if !ui.p.sees(q) {
        return;
    }
    let mut a = q.inset(5.0, 5.0);
    let line = a.cut_bottom(20.0);
    tile(ui, i, a, 11.0);
    if st.clips_selecting {
        let cb = rect(a.x + 5.0, a.y + 5.0, 22.0, 22.0);
        ui.p.fill(cb, 7.0, if checked { c.accent } else { Color::BLACK.alpha(0.55) });
        ui.p.icon(if checked { g::CHECK_SQUARE } else { g::SQUARE }, cb, 14.0, if checked { c.on_accent } else { Color::WHITE });
    } else {
        let del = rect(a.right() - 25.0, a.y + 5.0, 20.0, 20.0);
        ui.p.fill(del, 10.0, Color::BLACK.alpha(0.55));
        ui.p.icon(g::DELETE, del, 11.5, Color::WHITE);
        ui.spot(del, tr("Delete"), 10.0, Act::ClipsDelete(i.id)).tip = Some(tr("Delete").into());
        if i.pinned {
            let b = rect(a.x + 5.0, a.y + 5.0, 20.0, 20.0);
            ui.p.fill(b, 10.0, c.accent);
            ui.p.icon(g::PIN, b, 10.0, c.on_accent);
        }
    }
    let when = ago(st, i.at);
    let w = ui.p.measure(&when, 11.0, 400) + 3.0;
    let mut line = line.inset(4.0, 0.0);
    ui.right(&when, line.cut_right(w), 11.0, 400, c.faint);
    let t = fit_preview(ui, &title(i), line.w, 11.5, 400);
    ui.text(&t, line, 11.5, 400, c.dim);
}

fn base(path: &str) -> &str {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path)
}
/// What a copied thing is called.
pub fn title(i: &StashItem) -> String {
    match &i.kind {
        StashKind::Text(_) => match i.link() {
            Some(l) => l.split_once("://").map_or(l, |x| x.1).trim_start_matches("www.").trim_end_matches('/').to_string(),
            None => i.line(),
        },
        StashKind::Files(f) => {
            let first = f.first().map(|f| base(f)).unwrap_or_default();
            if f.len() > 1 {
                format!("{first} +{}", f.len() - 1)
            } else {
                first.to_string()
            }
        }
        StashKind::Image(_) if i.shot() => tr("Screenshot").into(),
        StashKind::Image(_) => tr("Picture").into(),
        StashKind::Code { code, .. } => super::bar::spaced(code),
    }
}
/// A few words more.
pub fn about(i: &StashItem) -> String {
    match &i.kind {
        StashKind::Image(_) => i.picture.map_or(String::new(), |p| format!("{} × {}", p.w, p.h)),
        StashKind::Code { from, .. } => tr("Code from {}").replace("{}", from),
        StashKind::Text(t) => match t.chars().filter(|c| !c.is_whitespace()).count() {
            n if n > 60 && i.link().is_none() => plural(n as u64, "character", "characters"),
            _ => String::new(),
        },
        StashKind::Files(f) => f.first().and_then(|f| f.rsplit_once(['\\', '/'])).map(|(dir, _)| base(dir).to_string()).unwrap_or_default(),
    }
}
/// The small picture of it: itself, its icon, its colour, or a sign.
pub fn tile(ui: &Ui, i: &StashItem, r: Rect, radius: f32) {
    let c = ui.c;
    if !ui.p.sees(r) {
        return;
    }
    let sign = match &i.kind {
        _ if i.face().is_some() => match i.face().and_then(|p| ui.st.icon(&format!("preview:{p}"))) {
            Some(b) => {
                ui.p.image(&b, r, radius, 1.0);
                return ui.p.stroke(r, radius, 1.0, c.line);
            }
            None => g::PICTURE,
        },
        StashKind::Text(_) if i.link().is_some() => g::LINK,
        StashKind::Text(_) => match i.color() {
            Some(col) => {
                ui.p.fill(r, radius, col);
                return ui.p.stroke(r, radius, 1.0, c.line);
            }
            None => g::TEXT,
        },
        StashKind::Code { .. } => g::KEY,
        StashKind::Files(f) => {
            let s = (r.h * 0.74).min(34.0);
            return ui.picture(&IconRef::File(f.first().cloned().unwrap_or_default()), r.center(s, s));
        }
        StashKind::Image(_) => g::PICTURE,
    };
    ui.p.fill(r, radius, c.track);
    ui.p.icon(sign, r, (r.h * 0.4).min(22.0), c.dim);
}

/// A closer look at what is selected, and all that can be done with it.
fn closer(ui: &mut Ui, i: &StashItem, a: Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.card(a);
    let mut a = a.inset(12.0, 12.0);
    let mut row = a.cut_bottom(36.0);
    let mut more = vec![(g::COPY, tr("Only copy"), Act::StashCopy(i.id))];
    match &i.kind {
        StashKind::Image(p) => more.extend([(g::EDIT, tr("Draw on it"), Act::Edit(p.clone())), (g::FOLDER, tr("Show in folder"), Act::Reveal(p.clone()))]),
        StashKind::Files(f) => more.extend(f.first().map(|f| (g::FOLDER, tr("Show in folder"), Act::Reveal(f.clone())))),
        StashKind::Text(_) => more.extend(i.link().map(|l| (g::GLOBE, tr("Open link"), Act::Url(l.into())))),
        StashKind::Code { .. } => {}
    }
    more.push(if i.pinned { (g::UNPIN, tr("Unpin"), Act::StashPin(i.id)) } else { (g::PIN, tr("Keep"), Act::StashPin(i.id)) });
    more.push((g::DELETE, tr("Delete"), Act::ClipsDelete(i.id)));
    for (glyph, label, act) in more.into_iter().rev() {
        ui.icon_button(row.cut_right(36.0).center(34.0, 34.0), glyph, label, act).tip = Some(label.into());
    }
    row.cut_right(6.0);
    ui.button(row, None, tr("Paste"), Kind::Primary, Act::Paste(i.id));
    a.cut_bottom(10.0);

    let mut facts = vec![ago(st, i.at), about(i)];
    if let Some(p) = i.picture.filter(|p| p.bytes > 0) {
        facts.push(bytes(p.bytes));
    }
    facts.retain(|f| !f.is_empty());
    ui.center(&facts.join(" · "), a.cut_bottom(18.0), 11.5, 400, c.dim);
    if !matches!(i.kind, StashKind::Text(_)) {
        ui.center(&title(i), a.cut_bottom(22.0), 14.0, 600, c.text);
    }
    a.cut_bottom(8.0);

    if let Some(p) = i.face() {
        let large = st.icon(&format!("{BIG}{p}"));
        match large.or_else(|| st.icon(&format!("preview:{p}"))) {
            Some(b) => framed(ui, &b, a),
            None => ui.p.icon(g::PICTURE, a, 34.0, c.faint),
        }
        return;
    }
    match &i.kind {
        StashKind::Text(t) => match i.color() {
            Some(col) => {
                ui.p.fill(a, 12.0, col);
                let ink = if col.luminance() > 0.4 { smooth_core::color::Color::BLACK } else { smooth_core::color::Color::WHITE };
                ui.center(t.trim(), a, 22.0, 600, ink);
            }
            None if i.link().is_some() => {
                let (t, w) = (t.trim(), a.w - 24.0);
                let h = ui.p.height(t, 12.5, 400, w).min(120.0);
                let mut a = a.center(w, 72.0 + 16.0 + 24.0 + 4.0 + h);
                tile(ui, i, a.cut_top(72.0).center(72.0, 72.0), 20.0);
                a.cut_top(16.0);
                let site = title(i);
                ui.center(site.split(['/', '?', '#']).next().unwrap_or(&site), a.cut_top(24.0), 17.0, 600, c.text);
                a.cut_top(4.0);
                ui.p.clip(a);
                ui.p.text(t, a, TextStyle { size: 12.5, weight: 400, align: Align::Center, color: c.accent, wrap: true });
                ui.p.unclip();
            }
            None if t.trim().chars().count() <= 90 && t.trim().lines().count() <= 3 => {
                let (t, w) = (t.trim(), a.w - 24.0);
                let h = ui.p.height(t, 19.0, 400, w).min(a.h);
                ui.p.text(t, a.center(w, h + 2.0), TextStyle { size: 19.0, weight: 400, align: Align::Center, color: c.text, wrap: true });
            }
            None => {
                let a = a.inset(3.0, 2.0);
                let t: String = t.trim_matches(['\r', '\n']).replace('\t', "    ").chars().take(1600).collect();
                ui.p.clip(a);
                ui.p.text(&t, a, TextStyle { size: 13.0, weight: 400, align: Align::Left, color: c.text, wrap: true });
                ui.p.unclip();
            }
        },
        StashKind::Files(f) if f.len() > 1 => {
            for f in f {
                if a.h < 30.0 {
                    break;
                }
                let mut r = a.cut_top(30.0);
                ui.picture(&IconRef::File(f.clone()), r.cut_left(24.0).center(22.0, 22.0));
                r.cut_left(9.0);
                ui.text(base(f), r, 12.5, 400, c.text);
            }
        }
        _ => tile(ui, i, a.center(96.0, 96.0), 22.0),
    }
}

fn history_title(i: &HistoryItem) -> String {
    match &i.kind {
        HistoryKind::Text { text } => text.lines().find(|l| !l.trim().is_empty()).unwrap_or(text).trim().to_string(),
        HistoryKind::Url { url } => url.split_once("://").map_or(url.as_str(), |x| x.1).trim_start_matches("www.").trim_end_matches('/').to_string(),
        HistoryKind::Color { hex, .. } => hex.clone(),
        HistoryKind::Image { .. } => tr("Picture").into(),
        HistoryKind::Files { paths } => {
            let first = paths.first().map(|f| base(f)).unwrap_or_default();
            if paths.len() > 1 { format!("{first} +{}", paths.len() - 1) } else { first.to_string() }
        }
    }
}

fn history_about(i: &HistoryItem) -> String {
    match &i.kind {
        HistoryKind::Image { w, h, .. } if *w > 0 && *h > 0 => format!("{w} × {h}"),
        HistoryKind::Color { raw, hex } if !raw.eq_ignore_ascii_case(hex) => raw.clone(),
        HistoryKind::Url { .. } => tr("Link").into(),
        HistoryKind::Text { text } => {
            let n = text.chars().filter(|c| !c.is_whitespace()).count();
            if n > 60 { plural(n as u64, "character", "characters") } else { String::new() }
        }
        HistoryKind::Files { paths } => paths.first().and_then(|f| f.rsplit_once(['\\', '/'])).map(|(d, _)| base(d).to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

fn history_glyph(i: &HistoryItem) -> char {
    match &i.kind {
        HistoryKind::Url { .. } => g::LINK,
        HistoryKind::Color { .. } => g::PICKER,
        HistoryKind::Image { .. } => g::PICTURE,
        HistoryKind::Files { .. } => g::FILE,
        HistoryKind::Text { .. } => g::TEXT,
    }
}

fn history_tile(ui: &Ui, i: &HistoryItem, r: Rect, radius: f32) {
    let c = ui.c;
    if !ui.p.sees(r) {
        return;
    }
    match &i.kind {
        HistoryKind::Color { hex, .. } => {
            if let Some(col) = Color::parse(hex) {
                ui.p.fill(r, radius, col);
                ui.p.stroke(r, radius, 1.0, c.line);
                return;
            }
        }
        HistoryKind::Image { .. } => {
            ui.picture(&IconRef::ClipThumb(i.id), r);
            ui.p.stroke(r, radius, 1.0, c.line);
            return;
        }
        HistoryKind::Files { paths } => {
            let s = (r.h * 0.74).min(34.0);
            ui.picture(&IconRef::File(paths.first().cloned().unwrap_or_default()), r.center(s, s));
            return;
        }
        _ => {}
    }
    ui.p.fill(r, radius, c.track);
    ui.p.icon(history_glyph(i), r, (r.h * 0.42).min(22.0), c.dim);
}

fn history_row(ui: &mut Ui, i: &HistoryItem, r: Rect, n: usize) {
    let st = ui.st;
    let q = r.inset(2.0, 2.5);
    let selecting = st.clips_selecting;
    let checked = st.clips_selected.contains(&i.id);
    let selected = !selecting && n == st.selected;
    let when = ago(st, i.at);
    let when_w = if when.is_empty() { 0.0 } else { ui.p.measure(&when, 11.0, 500).ceil() + 6.0 };
    let text_w = (q.w - 20.0 - if selecting { 28.0 } else { 0.0 } - 39.0 - if !selecting { 48.0 } else { 0.0 }).max(40.0);
    let title_w = (text_w - when_w - if i.pinned { 16.0 } else { 0.0 }).max(32.0);
    let title_s = history_title(i);
    let shown_title = fit_preview(ui, &title_s, title_w, 13.0, 600);
    let raw_sub = history_about(i);
    let shown_sub = if raw_sub.is_empty() { String::new() } else { fit_preview(ui, &raw_sub, text_w, 11.5, 500) };
    let thumb = st.clip_thumb(i.id);
    let swatch = match &i.kind {
        HistoryKind::Color { hex, .. } => Color::parse(hex),
        _ => None,
    };

    ui.clip_card_sprite(
        format!("clip:{}", i.id),
        q,
        shown_title,
        shown_sub,
        when,
        history_glyph(i),
        swatch,
        thumb,
        i.pinned,
        selected,
        selecting,
        checked,
        13.0,
        n as u16,
    );

    if selected {
        ui.out.ring = Some((q, 13.0));
    }
    let label = format!("{title_s}, {}", ago(st, i.at));
    if selecting {
        ui.spot(q, &label, 13.0, Act::ClipsToggleSelect(i.id)).role = Role::Toggle(checked);
    } else {
        ui.spot(q, &label, 13.0, Act::ClipPaste(i.id)).role = Role::Radio(selected);
        emit_row_action_buttons(ui, q, i.id, i.pinned, Act::ClipPin(i.id));
    }
}

fn history_cell(ui: &mut Ui, i: &HistoryItem, r: Rect, n: usize) {
    let (st, c) = (ui.st, ui.c);
    let q = rect(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 6.0);
    let checked = st.clips_selected.contains(&i.id);
    let on = !st.clips_selecting && n == st.selected;
    if on {
        ui.out.ring = Some((q, 15.0));
    } else if st.clips_selecting && checked {
        ui.p.fill(q, 15.0, c.accent.alpha(0.18));
        ui.p.stroke(q, 15.0, 1.4, c.accent);
    }
    let title_s = history_title(i);
    if st.clips_selecting {
        ui.spot(q, &format!("{title_s}, {}", ago(st, i.at)), 15.0, Act::ClipsToggleSelect(i.id)).role = Role::Toggle(checked);
    } else {
        ui.spot(q, &format!("{title_s}, {}", ago(st, i.at)), 15.0, Act::ClipPaste(i.id)).role = Role::Radio(on);
    }
    if !ui.p.sees(q) {
        return;
    }
    let mut a = q.inset(5.0, 5.0);
    let line = a.cut_bottom(20.0);
    history_tile(ui, i, a, 11.0);
    if st.clips_selecting {
        let cb = rect(a.x + 5.0, a.y + 5.0, 22.0, 22.0);
        ui.p.fill(cb, 7.0, if checked { c.accent } else { Color::BLACK.alpha(0.55) });
        ui.p.icon(if checked { g::CHECK_SQUARE } else { g::SQUARE }, cb, 14.0, if checked { c.on_accent } else { Color::WHITE });
    } else {
        let del = rect(a.right() - 25.0, a.y + 5.0, 20.0, 20.0);
        ui.p.fill(del, 10.0, Color::BLACK.alpha(0.55));
        ui.p.icon(g::DELETE, del, 11.5, Color::WHITE);
        ui.spot(del, tr("Delete"), 10.0, Act::ClipsDelete(i.id)).tip = Some(tr("Delete").into());
        if i.pinned {
            let b = rect(a.x + 5.0, a.y + 5.0, 20.0, 20.0);
            ui.p.fill(b, 10.0, c.accent);
            ui.p.icon(g::PIN, b, 10.0, c.on_accent);
        }
    }
    let when = ago(st, i.at);
    let w = ui.p.measure(&when, 11.0, 400) + 3.0;
    let mut line = line.inset(4.0, 0.0);
    ui.right(&when, line.cut_right(w), 11.0, 400, c.faint);
    let t = fit_preview(ui, &title_s, line.w, 11.5, 400);
    ui.text(&t, line, 11.5, 400, c.dim);
}

fn history_closer(ui: &mut Ui, i: &HistoryItem, a: Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.card(a);
    let mut a = a.inset(12.0, 12.0);
    let mut row = a.cut_bottom(36.0);
    let mut more = vec![(g::COPY, tr("Only copy"), Act::ClipCopy(i.id))];
    match &i.kind {
        HistoryKind::Url { url } => more.push((g::GLOBE, tr("Open link"), Act::Url(url.clone()))),
        HistoryKind::Image { path, .. } if !path.is_empty() => more.push((g::FOLDER, tr("Show in folder"), Act::Reveal(path.clone()))),
        HistoryKind::Files { paths } => {
            if let Some(f) = paths.first() {
                more.push((g::FOLDER, tr("Show in folder"), Act::Reveal(f.clone())));
            }
        }
        _ => {}
    }
    more.push(if i.pinned { (g::UNPIN, tr("Unpin"), Act::ClipPin(i.id)) } else { (g::PIN, tr("Keep"), Act::ClipPin(i.id)) });
    more.push((g::DELETE, tr("Delete"), Act::ClipsDelete(i.id)));
    for (glyph, label, act) in more.into_iter().rev() {
        ui.icon_button(row.cut_right(36.0).center(34.0, 34.0), glyph, label, act).tip = Some(label.into());
    }
    row.cut_right(6.0);
    ui.button(row, None, tr("Paste"), Kind::Primary, Act::ClipPaste(i.id));
    a.cut_bottom(10.0);

    let facts = [ago(st, i.at), history_about(i)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    ui.center(&facts, a.cut_bottom(18.0), 11.5, 400, c.dim);
    if !matches!(i.kind, HistoryKind::Text { .. }) {
        ui.center(&history_title(i), a.cut_bottom(22.0), 14.0, 600, c.text);
    }
    a.cut_bottom(8.0);

    match &i.kind {
        HistoryKind::Color { hex, .. } => {
            let col = Color::parse(hex).unwrap_or(c.accent);
            ui.p.fill(a, 12.0, col);
            ui.center(hex, a, 22.0, 700, ink_on(col));
        }
        HistoryKind::Url { url } => {
            let w = a.w - 24.0;
            let h = ui.p.height(url, 12.5, 400, w).min(120.0);
            let mut q = a.center(w, 72.0 + 16.0 + 24.0 + 4.0 + h);
            history_tile(ui, i, q.cut_top(72.0).center(72.0, 72.0), 20.0);
            q.cut_top(16.0);
            let site = history_title(i);
            ui.center(site.split(['/', '?', '#']).next().unwrap_or(&site), q.cut_top(24.0), 17.0, 600, c.text);
            q.cut_top(4.0);
            ui.p.clip(q);
            ui.p.text(url, q, TextStyle { size: 12.5, weight: 400, align: Align::Center, color: c.accent, wrap: true });
            ui.p.unclip();
        }
        HistoryKind::Image { .. } => {
            if let Some(b) = st.clip_thumb(i.id) {
                framed(ui, &b, a);
            } else {
                ui.p.icon(g::PICTURE, a, 34.0, c.faint);
            }
        }
        HistoryKind::Files { paths } => {
            for f in paths {
                if a.h < 30.0 {
                    break;
                }
                let mut r = a.cut_top(30.0);
                ui.picture(&IconRef::File(f.clone()), r.cut_left(24.0).center(22.0, 22.0));
                r.cut_left(9.0);
                ui.text(base(f), r, 12.5, 400, c.text);
            }
        }
        HistoryKind::Text { text } => {
            let a = a.inset(3.0, 2.0);
            let t: String = text.trim_matches(['\r', '\n']).replace('\t', "    ").chars().take(1600).collect();
            ui.p.clip(a);
            ui.p.text(&t, a, TextStyle { size: 13.0, weight: 400, align: Align::Left, color: c.text, wrap: true });
            ui.p.unclip();
        }
    }
}

/// A picture as large as fits, but a small one is not blown up much.
fn framed(ui: &Ui, b: &smooth_compose::Bitmap, a: Rect) {
    let (w, h) = (b.w as f32, b.h as f32);
    let k = (a.w / w).min(a.h / h).min(2.0);
    let r = a.center((w * k).round(), (h * k).round());
    let q = 12.0f32.min(r.w.min(r.h) / 4.0);
    ui.p.image(b, r, q, 1.0);
    ui.p.stroke(r, q, 1.0, ui.c.line);
}

const SHOT_W: f32 = 380.0;
const SHOT_PAD: f32 = 10.0;
const SHOT_FOOT: f32 = 40.0;

fn shot_item(st: &State) -> Option<&StashItem> {
    st.stash.get(st.shot?.id)
}
pub fn shot_size(st: &State) -> (f32, f32) {
    let shape = shot_item(st).and_then(|i| i.picture).map_or(0.6, |p| p.h as f32 / p.w.max(1) as f32);
    (SHOT_W, SHOT_PAD + ((SHOT_W - 2.0 * SHOT_PAD) * shape).clamp(96.0, 250.0).round() + 8.0 + SHOT_FOOT + SHOT_PAD)
}
/// The screenshot preview, ready to drag away, draw on, keep or delete.
pub fn shot(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(i) = shot_item(st) else { return };
    let Some(p) = i.face() else { return };
    let mut a = ui.p.area().inset(SHOT_PAD, SHOT_PAD);
    let mut foot = a.cut_bottom(SHOT_FOOT);
    a.cut_bottom(8.0);
    ui.p.fill(a, 18.0, c.well);
    if let Some(b) = st.icon(&format!("{BIG}{p}")) {
        let (w, h) = (b.w as f32, b.h as f32);
        let k = (a.w / w).min(a.h / h).min(2.0);
        let r = a.center(w * k, h * k);
        ui.p.image(&b, r, if r.h > a.h - 2.0 && r.w > a.w - 2.0 { 18.0 } else { 6.0 }, 1.0);
    }
    let s = ui.spot(a, &format!("{}: {}", tr("Screenshot"), tr("Draw on it")), 18.0, Act::Edit(p.into()));
    s.alt = Act::Open(What::Menu(Menu::Stash(i.id)));
    s.take = Some(i.id);
    s.glow = None;
    let keep = if i.pinned { (g::UNPIN, tr("Unpin")) } else { (g::PIN, tr("Keep")) };
    for (glyph, label, act) in [
        (g::DELETE, tr("Delete"), Act::ClipsDelete(i.id)),
        (keep.0, keep.1, Act::StashPin(i.id)),
        (g::FOLDER, tr("Show in folder"), Act::Reveal(p.into())),
        (g::EDIT, tr("Draw on it"), Act::Edit(p.into())),
    ] {
        ui.icon_button(foot.cut_right(36.0).center(34.0, 34.0), glyph, label, act);
    }
    foot.cut_left(8.0);
    foot.cut_right(4.0);
    ui.text(tr("Drag it anywhere"), rect(foot.x, foot.y + 3.0, foot.w, 19.0), 13.0, 600, c.text);
    ui.text(&about(i), rect(foot.x, foot.y + 21.0, foot.w, 16.0), 11.5, 400, c.dim);
}
