//! Start and search are one panel: typing turns the sleek 6-column launcher (with App Groups /
//! Folders and Edit Apps organization) into a smoothly-resizing 2-pane finder.
use crate::state::*;
use crate::ui::*;
use lumo_core::config::AppGroup;
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use std::collections::HashSet;

const PAD: f32 = 16.0;
const SEARCH_H: f32 = 48.0;
const FOOT_H: f32 = 46.0;
/// Panel-local origin of the Start body viewport (`a` inside `draw()`).
const BODY_X: f32 = PAD;
const BODY_Y: f32 = PAD + SEARCH_H + 10.0;
const COLS: usize = 6;
const TILE: f32 = 88.0;
const PAGE_ITEMS: usize = 12;
pub const ROWS: usize = 7;
const ROW: f32 = 46.0;
/// Right detail card base height (icon + title + subtitle + Open row) plus per-action line height.
const CARD: f32 = 196.0;
const LINE: f32 = 36.0;

/// What is pinned in Start: the user's choice, or else the taskbar's pins.
pub fn pinned(st: &State) -> Vec<String> {
    match &st.cfg.bar.start_pins {
        Some(p) => p.clone(),
        None => st.pins().to_vec(),
    }
}

/// Top-level standalone pinned apps (those not already grouped into an `AppGroup` folder).
fn loose_pins(st: &State) -> Vec<String> {
    let grouped: HashSet<&str> = st.cfg.bar.start_groups.iter().flat_map(|g| g.apps.iter().map(|s| s.as_str())).collect();
    pinned(st).into_iter().filter(|id| !grouped.contains(id.as_str())).collect()
}

/// Visible installed apps shown in Start All Apps / Group pickers (filters driver/TAP/DCO clutter).
fn listed(st: &State) -> Vec<&lumo_platform::apps::App> {
    st.visible_apps()
}

fn searching(st: &State) -> bool {
    !st.draft(Field::Search).trim().is_empty()
}

fn group_body_height(st: &State, grp: &AppGroup) -> f32 {
    let own_rows = grp.apps.len().div_ceil(COLS).max(1) as f32;
    let base = 44.0 + own_rows * TILE;
    if st.start_editing || grp.apps.is_empty() {
        let avail = listed(st).len().div_ceil(COLS).clamp(1, 4) as f32;
        base + 30.0 + avail * TILE
    } else {
        base
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    if searching(st) {
        if st.results.is_empty() {
            return (556.0f32.min(ctx.w - 24.0), (PAD + SEARCH_H + 10.0 + 112.0 + 10.0 + 28.0 + PAD).min(ctx.h - 24.0));
        }
        let n = st.results.len().min(ROWS);
        let list_h = n as f32 * ROW;
        let idx = st.search_selected.min(st.results.len().saturating_sub(1));
        let sel_h = st.results.get(idx).map_or(CARD, |h| CARD + h.more.len().min(4) as f32 * LINE);
        let body_h = list_h.max(sel_h);
        return (684.0f32.min(ctx.w - 24.0), (PAD + SEARCH_H + 10.0 + body_h + 12.0 + 30.0 + PAD).min(ctx.h - 24.0));
    }
    if let Some(gid) = st.open_group.as_deref() {
        if let Some(grp) = st.group_by_id(gid) {
            let list = group_body_height(st, grp).min(380.0);
            return (556.0f32.min(ctx.w - 24.0), (PAD + SEARCH_H + 10.0 + list + 10.0 + FOOT_H + PAD).min(ctx.h - 24.0));
        }
    }
    if st.start_all_apps {
        let rows = listed(st).len().div_ceil(COLS).clamp(2, 4) as f32;
        let list = 32.0 + rows * TILE;
        return (556.0f32.min(ctx.w - 24.0), (PAD + SEARCH_H + 10.0 + list + 10.0 + FOOT_H + PAD).min(ctx.h - 24.0));
    }
    let count = st.cfg.bar.start_groups.len() + loose_pins(st).len();
    let pages = count.div_ceil(PAGE_ITEMS).max(1);
    let page_count = if st.start_editing { count } else { count.min(PAGE_ITEMS) };
    let rows = page_count.div_ceil(COLS).clamp(1, 2) as f32;
    let dots_h = if !st.start_editing && pages > 1 { 20.0 } else { 0.0 };
    let edit_extra = if st.start_editing {
        let all_rows = listed(st).len().div_ceil(COLS).clamp(1, 2) as f32;
        54.0 + all_rows * TILE
    } else {
        0.0
    };
    let list = (10.0 + rows * TILE + dots_h + edit_extra).min(380.0);
    (556.0f32.min(ctx.w - 24.0), (PAD + SEARCH_H + 10.0 + list + 10.0 + FOOT_H + PAD).min(ctx.h - 24.0))
}

fn draw_keycap(ui: &Ui, r: Rect, label: &str) {
    let c = ui.c;
    ui.p.fill(r, 6.0, c.track);
    ui.center(label, r, 10.5, 600, c.dim);
}

/// Frameless Spotlight-quality top search header directly on the panel glass
/// (matching live_audit_v6/11_search_idle.png & 11c_search_set.png).
fn draw_search_bar(ui: &mut Ui, r: Rect) {
    let c = ui.c;
    let esc_w = (ui.p.measure("Esc", 11.2, 600) + 16.0).max(36.0);
    let esc_r = rect(r.right() - esc_w - 4.0, r.cy() - 12.0, esc_w, 24.0);
    let field_hit = rect(r.x, r.y, (esc_r.x - r.x - 8.0).max(40.0), r.h);

    let mut inner = rect(r.x + 6.0, r.y, (esc_r.x - r.x - 16.0).max(20.0), r.h);
    ui.p.icon(g::SEARCH, inner.cut_left(22.0), 19.0, c.text.alpha(0.88));
    inner.cut_left(11.0);

    let prompt = tr("Apps, panels, files, maths");
    let s = ui.spot(field_hit, prompt, 12.0, Act::Field(Field::Search));
    s.role = Role::Field;
    s.glow = None;
    let empty_display = ui.st.drafts.get(&Field::Search).is_none_or(|t| t.display_text().is_empty());
    if empty_display {
        // Always bounce the Start search prompt on fresh open, even when Search immediately takes focus!
        ui.enter_heading("start:hdr:prompt", prompt, inner, 17.0, 500, c.faint, lumo_compose::Align::Left);
        ui.out.edits.push((Field::Search, inner, 17.0));
        if ui.st.field == Some(Field::Search) {
            ui.out.caret = Some(rect(inner.x, inner.cy() - 17.0 * 0.7, 1.6, 17.0 * 1.4));
        }
    } else {
        ui.edit(inner, Field::Search, prompt, 17.0);
    }

    draw_keycap(ui, esc_r, "Esc");
    ui.spot(esc_r, tr("Close"), 6.0, Act::Close).tip = Some(tr("Close").into());
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::search_bar());
    let top = a.cut_top(SEARCH_H);
    draw_search_bar(ui, top);
    if searching(st) {
        ui.p.fill(rect(a.x, a.y + 1.0, a.w, 1.0), 0.5, c.line);
        a.cut_top(10.0);
        st.start_tile_rects.borrow_mut().clear();
        *st.start_group_rect.borrow_mut() = None;
        return results(ui, a);
    }
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);

    let mut foot = a.cut_bottom(FOOT_H);
    ui.section_break(a.bottom() - 4.0);
    a.cut_bottom(8.0);
    ui.p.fill(rect(foot.x, foot.y, foot.w, 1.0), 0.5, c.line);
    foot.cut_top(8.0);

    let total_h = if let Some(grp) = st.open_group.as_deref().and_then(|id| st.group_by_id(id)) {
        let own_rows = grp.apps.len().div_ceil(COLS).max(1) as f32;
        let grp_h = (44.0 + own_rows * TILE).min(a.h);
        *st.start_group_rect.borrow_mut() = Some(rect(a.x, a.y, a.w, grp_h));
        group_body_height(st, grp)
    } else if st.start_all_apps {
        *st.start_group_rect.borrow_mut() = None;
        32.0 + listed(st).len().div_ceil(COLS).max(1) as f32 * TILE
    } else {
        *st.start_group_rect.borrow_mut() = None;
        let count = st.cfg.bar.start_groups.len() + loose_pins(st).len();
        if st.start_editing {
            32.0 + count.div_ceil(COLS).max(1) as f32 * TILE + 28.0 + 30.0 + listed(st).len().div_ceil(COLS).max(1) as f32 * TILE
        } else {
            let pages = count.div_ceil(PAGE_ITEMS).max(1);
            let page = st.start_page.min(pages - 1);
            // Keep pagination dots (`— •`) steady in Chrome while ONLY the 6×2 pinned grid slides!
            if pages > 1 {
                let dots_bar = a.cut_bottom(20.0);
                let total_w = 18.0 + (pages - 1) as f32 * (6.0 + 7.0);
                let mut dx = dots_bar.cx() - total_w / 2.0;
                for p in 0..pages {
                    let active = p == page;
                    let dw = if active { 18.0 } else { 6.0 };
                    let dr = rect(dx, dots_bar.cy() - 2.5, dw, 5.0);
                    ui.p.fill(dr, 2.5, if active { c.text } else { c.track });
                    let hit = rect(dx - 4.0, dots_bar.y, dw + 8.0, dots_bar.h);
                    ui.spot(hit, &format!("{}", p + 1), 6.0, Act::StartPage(p)).role = Role::Radio(active);
                    dx += dw + 7.0;
                }
            }
            let page_count = count.min(PAGE_ITEMS);
            10.0 + page_count.div_ceil(COLS).max(1) as f32 * TILE
        }
    };
    ui.out.body = Some((a, total_h));

    // Left footer buttons matching Screenshot 11: quiet `Personalize` + pill `Edit apps`.
    {
        let label = tr("Personalize");
        // inset(10,0)*2 + icon(18) + gap(8) + extra safety margin for 1.5× DPI / localized strings.
        let bw = ui.p.measure(label, 13.5, 600).ceil() + 56.0;
        let b = foot.cut_left(bw).center(bw, 36.0);
        let mut inner = b.inset(10.0, 0.0);
        ui.p.icon(g::SLIDERS, inner.cut_left(18.0), 17.5, c.text);
        inner.cut_left(8.0);
        ui.text(label, inner, 13.5, 600, c.text);
        ui.spot(b, label, 18.0, Act::Open(What::Settings(Page::Look)));
        foot.cut_left(8.0);
    }
    {
        let label = if st.start_editing { tr("Done editing") } else { tr("Edit apps") };
        // inset(13,0)*2 + icon(18) + gap(8) + extra safety margin so it never truncates at 1.5× DPI.
        let bw = ui.p.measure(label, 13.5, 700).ceil() + 62.0;
        let b = foot.cut_left(bw).center(bw, 36.0);
        let active = st.start_editing;
        ui.p.fill(b, 18.0, if active { c.accent } else { c.card });
        let fg = if active { c.on_accent } else { c.text };
        let mut inner = b.inset(13.0, 0.0);
        ui.p.icon(if active { g::CHECK } else { g::EDIT }, inner.cut_left(18.0), 16.5, fg);
        inner.cut_left(8.0);
        ui.text(label, inner, 13.5, 700, fg);
        ui.spot(b, label, 18.0, Act::ToggleStartEdit).role = Role::Toggle(active);
    }

    // Right footer: 4 uniform Coolicons power buttons in exact order: Lock, Sleep, Restart, Shut down.
    for (gl, label, act) in [
        (g::POWER, tr("Shut down"), Act::Session(Session::ShutDown)),
        (g::RESTART, tr("Restart"), Act::Session(Session::Restart)),
        (g::MOON, tr("Sleep"), Act::Session(Session::Sleep)),
        (g::LOCK, tr("Lock"), Act::Session(Session::Lock)),
    ] {
        let b = foot.cut_right(38.0).center(34.0, 34.0);
        ui.p.icon(gl, b, 18.5, c.text);
        ui.spot(b, label, 17.0, act).tip = Some(label.into());
    }

    // If dragging an app outside an open group container, show a crisp ungroup banner in chrome.
    if let Some(drag) = &st.start_drag {
        if matches!(drag.target, Some(StartDrop::PullOutOfGroup(_))) {
            let lbl = tr("Drop outside to ungroup");
            let bw = ui.p.measure(lbl, 12.0, 700).ceil() + 26.0;
            let pill = rect(a.cx() - bw / 2.0, foot.y - 36.0, bw, 28.0);
            ui.p.fill(pill, 14.0, c.accent);
            ui.center(lbl, pill, 12.0, 700, c.on_accent);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tile(
    ui: &mut Ui,
    r: Rect,
    id: &str,
    act: Act,
    alt_menu: Menu,
    badge: Option<(char, lumo_core::color::Color, Act)>,
    draggable: bool,
    enter_order: Option<usize>,
    drop_target: bool,
) {
    let name = ui.st.app_name(id);
    let q = r.inset(3.0, 2.0);
    let rad = ui.c.card_radius.min(14.0);
    let is_dragging_self = ui.st.start_drag.as_ref().is_some_and(|d| d.app_id == id);
    if is_dragging_self {
        ui.p.fill(q, rad, ui.c.well);
        ui.p.stroke(q, rad, 1.2, ui.c.line);
    } else if ui.c.pack == lumo_core::color::Pack::Pebbles {
        ui.p.fill(q, rad, ui.c.card.alpha(0.65));
    }
    let key = ui.st.cfg.bar.icons.get(id).map_or(id, |s| s.as_str());
    if !is_dragging_self {
        let icon_r = rect(q.cx() - 23.0, q.y + 4.0, 46.0, 46.0);
        if draggable || enter_order.is_some() || drop_target {
            let bmp = ui.st.icon(key);
            let entrance = enter_order.map_or(Entrance::new(0, 0.0, 1.0), Entrance::tile);
            let pop_seq = ui.st.group_pop_seq_for(id);
            ui.group_tile_sprite(
                format!("start:tile:{id}"),
                icon_r,
                vec![bmp],
                name.clone(),
                false,
                drop_target,
                pop_seq,
                entrance,
            );
        } else {
            ui.picture(&IconRef::App(key.into()), icon_r.inset(2.0, 2.0));
        }
    }
    let label_r = rect(q.x + 3.0, q.y + 52.0, q.w - 6.0, 29.0);
    ui.p.text(
        &name,
        label_r,
        lumo_compose::TextStyle {
            size: 11.5,
            weight: 600,
            align: lumo_compose::Align::Center,
            color: if is_dragging_self { ui.c.faint } else { ui.c.text },
            wrap: true,
        },
    );
    if let Some((gl, col, b_act)) = badge {
        let br = rect(q.right() - 20.0, q.y + 2.0, 18.0, 18.0);
        let main_hit = rect(q.x, q.y, q.w, q.h);
        let s = ui.spot(main_hit, &name, rad, act);
        s.alt = Act::Open(What::Menu(alt_menu));
        if draggable {
            s.drag = Some(id.to_string());
        }
        ui.p.circle(br.cx(), br.cy(), 9.0, col);
        ui.p.icon(gl, br, 10.5, ink_on(col));
        ui.spot(br, tr("Remove"), 9.0, b_act);
    } else {
        let s = ui.spot(q, &name, rad, act);
        s.alt = Act::Open(What::Menu(alt_menu));
        if draggable {
            s.drag = Some(id.to_string());
        }
    }
}

/// Draw lifted ghost preview tile at the dragged pointer coordinate inside `body`.
fn draw_drag_ghost(ui: &Ui, drag: &StartDrag) {
    let c = ui.c;
    let gx = drag.pos.0 - BODY_X;
    let gy = drag.pos.1 - BODY_Y;
    let ghost = rect(gx - 34.0, gy - 34.0, 68.0, 68.0);
    ui.p.fill(ghost.inset(-2.0, -2.0), 18.0, c.accent.alpha(0.20));
    ui.p.fill(ghost, 16.0, c.raised);
    ui.p.stroke(ghost, 16.0, 1.5, c.accent);
    let key = ui.st.cfg.bar.icons.get(&drag.app_id).map_or(drag.app_id.as_str(), |s| s.as_str());
    ui.picture(&IconRef::App(key.into()), ghost.center(42.0, 42.0));
}

/// 2×2 mini-icon App Group / Folder tile in the Start Pinned grid powered by `ui.group_tile_sprite`
/// (smooth `1.06×` drop-folder bloom when dragging an app over it + `1.10 -> 1.0` merge/open pop!).
fn folder_tile(ui: &mut Ui, r: Rect, grp: &AppGroup, editing: bool, drop_target: bool, enter_order: Option<usize>) {
    let c = ui.c;
    let q = r.inset(3.0, 2.0);
    let rad = c.card_radius.min(14.0);
    let box_r = rect(q.cx() - 24.0, q.y + 3.0, 48.0, 48.0);
    let icons: Vec<_> = grp
        .apps
        .iter()
        .take(4)
        .map(|id| {
            let key = ui.st.cfg.bar.icons.get(id).map_or(id.as_str(), |s| s.as_str());
            ui.st.icon(key)
        })
        .collect();
    let name = if grp.name.trim().is_empty() { tr("Group") } else { grp.name.trim() };
    let entrance = enter_order.map_or(Entrance::new(0, 0.0, 1.0), Entrance::tile);
    let pop_seq = ui.st.group_pop_seq_for(&grp.id);
    ui.group_tile_sprite(
        format!("start:group:{}", grp.id),
        box_r,
        icons,
        name,
        true,
        drop_target,
        pop_seq,
        entrance,
    );

    ui.p.text(
        name,
        rect(q.x + 2.0, q.y + 53.0, q.w - 4.0, 28.0),
        lumo_compose::TextStyle { size: 11.5, weight: 700, align: lumo_compose::Align::Center, color: c.text, wrap: true },
    );

    if editing {
        let del = rect(box_r.right() - 10.0, box_r.y - 4.0, 18.0, 18.0);
        let s = ui.spot(q, name, rad, Act::GroupOpen(Some(grp.id.clone())));
        s.alt = Act::Open(What::Menu(Menu::StartGroup(grp.id.clone())));
        ui.p.circle(del.cx(), del.cy(), 9.0, c.bad);
        ui.p.icon(g::CLOSE, del, 10.0, ink_on(c.bad));
        ui.spot(del, tr("Delete"), 9.0, Act::GroupDelete(grp.id.clone()));
    } else {
        let s = ui.spot(q, name, rad, Act::GroupOpen(Some(grp.id.clone())));
        s.alt = Act::Open(What::Menu(Menu::StartGroup(grp.id.clone())));
    }
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    st.start_tile_rects.borrow_mut().clear();

    // Expanded App Group / Folder view inside Start.
    if let Some(grp) = st.open_group.as_deref().and_then(|id| st.group_by_id(id)).cloned() {
        let own_rows = grp.apps.len().div_ceil(COLS).max(1) as f32;
        let grp_box = rect(a.x, a.y, a.w, 44.0 + own_rows * TILE);
        let pulling_out = st.start_drag.as_ref().is_some_and(|d| matches!(d.target, Some(StartDrop::PullOutOfGroup(_))));
        if pulling_out {
            ui.p.fill(grp_box, 16.0, c.accent.alpha(0.08));
            ui.p.stroke(grp_box, 16.0, 1.6, c.accent);
        }

        let mut bar = a.cut_top(38.0);
        a.cut_top(6.0);
        let back = bar.cut_left(32.0).center(30.0, 30.0);
        ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
        ui.p.icon(g::LEFT, back, 15.0, c.text);
        ui.spot(back, tr("Back"), 15.0, Act::GroupOpen(None));
        bar.cut_left(10.0);

        if st.start_editing {
            let del_w = ui.p.measure(tr("Delete"), 12.0, 700).ceil() + 24.0;
            let dr = bar.cut_right(del_w).center(del_w, 30.0);
            ui.p.fill(dr, 15.0, c.bad.alpha(0.16));
            ui.center(tr("Delete"), dr, 12.0, 700, c.bad);
            ui.spot(dr, tr("Delete"), 15.0, Act::GroupDelete(grp.id.clone()));
            bar.cut_right(8.0);
            ui.field(bar, Field::GroupName, tr("Group name"), Some(g::EDIT), 13.5);
        } else {
            let edit_lbl = tr("Edit");
            let edit_w = ui.p.measure(edit_lbl, 12.0, 600).ceil() + 22.0;
            ui.button(bar.cut_right(edit_w).center(edit_w, 28.0), None, edit_lbl, Kind::Normal, Act::ToggleStartEdit);
            bar.cut_right(8.0);
            let name = if grp.name.trim().is_empty() { tr("Group") } else { grp.name.trim() };
            ui.text(name, bar, 15.5, 700, c.text);
        }

        if grp.apps.is_empty() {
            ui.center(tr("Pick apps below to add to this group"), a.cut_top(TILE), 12.5, 500, c.faint);
        } else {
            let total_rows = grp.apps.len().div_ceil(COLS).max(1);
            for (ri, row) in grp.apps.chunks(COLS).enumerate() {
                for (ci, (id, r)) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)).enumerate() {
                    let act = if st.start_editing {
                        Act::GroupToggleApp(grp.id.clone(), id.clone())
                    } else {
                        Act::Launch(id.clone())
                    };
                    let badge = st.start_editing.then(|| (g::CLOSE, c.bad, Act::GroupToggleApp(grp.id.clone(), id.clone())));
                    let order = (total_rows.saturating_sub(1 + ri)) * 2 + (ci / 2);
                    tile(ui, r, id, act, Menu::StartGroupApp(id.clone(), grp.id.clone()), badge, true, Some(order), false);
                }
            }
        }

        if st.start_editing || grp.apps.is_empty() {
            a.cut_top(6.0);
            ui.text(tr("Add apps to group"), a.cut_top(24.0).inset(6.0, 0.0), 12.5, 700, c.dim);
            let avail: Vec<_> = listed(st).into_iter().filter(|app| !grp.apps.contains(&app.id)).collect();
            for row in avail.chunks(COLS) {
                for (app, r) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)) {
                    let act = Act::GroupToggleApp(grp.id.clone(), app.id.clone());
                    tile(ui, r, &app.id, act.clone(), Menu::StartApp(app.id.clone()), Some((g::ADD, c.accent, act)), false, None, false);
                }
            }
        }
        if let Some(drag) = &st.start_drag {
            draw_drag_ghost(ui, drag);
        }
        return;
    }

    // All Apps directory (filtered via `st.visible_apps()` so driver/TAP/DCO shortcuts stay hidden).
    if st.start_all_apps {
        let mut head = a.cut_top(32.0);
        let back_lbl = tr("Pinned");
        let bw = ui.p.measure(back_lbl, 12.0, 600).ceil() + 26.0;
        ui.button(head.cut_right(bw).center(bw, 26.0), None, back_lbl, Kind::Normal, Act::ToggleStartAllApps);
        ui.text(tr("All apps"), head.inset(6.0, 0.0), 13.0, 700, c.dim);
        for row in listed(st).chunks(COLS) {
            for (app, r) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)) {
                tile(ui, r, &app.id, Act::Launch(app.id.clone()), Menu::StartApp(app.id.clone()), None, false, None, false);
            }
        }
        return;
    }

    // Top-level Pinned grid: App Groups (2×2 mini-icon folders) + standalone pinned apps.
    // Drag any app onto another app or group to create/join groups cleanly (zero extra group buttons).
    // Swipe left/right with touchpad (`WM_MOUSEHWHEEL`) or click pagination dots (`— •`) to turn pages!
    if st.start_editing {
        let mut head = a.cut_top(32.0);
        let hint = tr("Drag an app onto another to group");
        let hw = ui.p.measure(hint, 11.5, 500).ceil() + 8.0;
        ui.right(hint, head.cut_right(hw.min(head.w * 0.68)), 11.5, 500, c.faint);
        ui.text(tr("Pinned"), head.inset(6.0, 0.0), 13.0, 700, c.dim);
    } else {
        a.cut_top(4.0);
    }

    enum Entry<'a> {
        Group(&'a AppGroup),
        App(String, usize),
    }
    let mut entries: Vec<Entry> = st.cfg.bar.start_groups.iter().map(Entry::Group).collect();
    for (idx, id) in loose_pins(st).into_iter().enumerate() {
        entries.push(Entry::App(id, idx));
    }

    if entries.is_empty() && !st.start_editing {
        ui.text(tr("Right-click an app to pin it here"), a.cut_top(TILE).inset(6.0, 0.0), 12.5, 500, c.faint);
        return;
    }

    let pages = entries.len().div_ceil(PAGE_ITEMS).max(1);
    let page = st.start_page.min(pages - 1);
    let (start_i, slice) = if st.start_editing {
        (0, &entries[..])
    } else {
        let s = page * PAGE_ITEMS;
        let e = (s + PAGE_ITEMS).min(entries.len());
        (s, &entries[s..e])
    };

    let mut tile_rects_local: Vec<(String, bool, Rect)> = Vec::new();
    let mut body_tile_rects: Vec<Rect> = Vec::new();
    let mut slot_idx = start_i;
    let vis_rows = slice.len().div_ceil(COLS).clamp(1, 2);

    for (ri, row) in slice.chunks(COLS).enumerate() {
        for (ci, (entry, r)) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)).enumerate() {
            let stack_here = st.start_drag.as_ref().is_some_and(|d| d.target == Some(StartDrop::StackOn(slot_idx)));
            // Bottom-up staggered wave on visible rows (bottom row rises first, then top row).
            let order = (ri < 3).then(|| (vis_rows.saturating_sub(1 + ri)) * 3 + (ci / 2));
            match entry {
                Entry::Group(grp) => {
                    tile_rects_local.push((grp.id.clone(), true, r.offset(BODY_X, BODY_Y)));
                    body_tile_rects.push(r);
                    folder_tile(ui, r, grp, st.start_editing, stack_here, order);
                    slot_idx += 1;
                }
                Entry::App(id, idx) => {
                    tile_rects_local.push((id.clone(), false, r.offset(BODY_X, BODY_Y)));
                    body_tile_rects.push(r);
                    let badge = st.start_editing.then(|| (g::CLOSE, c.bad, Act::StartPin(id.clone(), false)));
                    tile(ui, r, id, Act::Launch(id.clone()), Menu::StartApp(id.clone()), badge, true, order, stack_here);
                    if st.start_editing && *idx > 0 {
                        let q = r.inset(3.0, 2.0);
                        let ml = rect(q.x + 2.0, q.y + 2.0, 18.0, 18.0);
                        ui.p.circle(ml.cx(), ml.cy(), 9.0, c.track);
                        ui.p.icon(g::LEFT, ml, 10.5, c.text);
                        ui.spot(ml, tr("Earlier"), 9.0, Act::StartPinMove(*idx, -1));
                    }
                    if stack_here {
                        let q = r.inset(2.0, 1.0);
                        let lbl = tr("Group");
                        let bw = ui.p.measure(lbl, 10.0, 700).ceil() + 12.0;
                        let badge_r = rect(q.cx() - bw / 2.0, q.y + 2.0, bw, 16.0);
                        ui.p.fill(badge_r, 8.0, c.accent);
                        ui.center(lbl, badge_r, 10.0, 700, c.on_accent);
                    }
                    slot_idx += 1;
                }
            }
        }
    }
    *st.start_tile_rects.borrow_mut() = tile_rects_local;

    // `Edit apps` checkmark-tinted "All your apps" picker right below Pinned (matching live_audit/18_start_edit.png).
    if st.start_editing {
        a.cut_top(4.0);
        ui.text(tr("Click one to move it or take it out."), a.cut_top(24.0).inset(6.0, 0.0), 12.0, 500, c.dim);
        ui.text(tr("All your apps"), a.cut_top(28.0).inset(6.0, 0.0), 14.0, 700, c.text);
        let pin_set: HashSet<String> = pinned(st).into_iter().collect();
        for row in listed(st).chunks(COLS) {
            for (app, r) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)) {
                let is_pin = pin_set.contains(&app.id);
                let q = r.inset(3.0, 2.0);
                let rad = c.card_radius.min(14.0);
                if is_pin {
                    ui.p.fill(q, rad, c.accent.alpha(0.16));
                    ui.p.stroke(q, rad, 1.1, c.accent.alpha(0.38));
                } else {
                    ui.p.fill(q, rad, c.card);
                }
                let key = st.cfg.bar.icons.get(&app.id).map_or(app.id.as_str(), |s| s.as_str());
                ui.picture(&IconRef::App(key.into()), rect(q.cx() - 21.0, q.y + 6.0, 42.0, 42.0));
                ui.p.text(
                    &app.name,
                    rect(q.x + 3.0, q.y + 52.0, q.w - 6.0, 29.0),
                    lumo_compose::TextStyle { size: 11.5, weight: if is_pin { 700 } else { 600 }, align: lumo_compose::Align::Center, color: c.text, wrap: true },
                );
                if is_pin {
                    let chk = rect(q.right() - 21.0, q.y + 4.0, 17.0, 17.0);
                    ui.p.circle(chk.cx(), chk.cy(), 8.5, c.accent);
                    ui.p.icon(g::CHECK, chk, 10.0, c.on_accent);
                }
                let s = ui.spot(q, &app.name, rad, Act::StartPin(app.id.clone(), !is_pin));
                s.role = Role::Toggle(is_pin);
            }
        }
    }

    // Live drag overlays: vertical reorder insertion bar + lifted floating ghost icon.
    if let Some(drag) = &st.start_drag {
        if let Some(StartDrop::Reorder(ins)) = drag.target {
            if !body_tile_rects.is_empty() {
                let bar = if ins < body_tile_rects.len() {
                    let tr_r = body_tile_rects[ins];
                    rect(tr_r.x - 2.0, tr_r.y + 10.0, 4.0, 56.0)
                } else {
                    let tr_r = *body_tile_rects.last().unwrap();
                    rect(tr_r.right() - 2.0, tr_r.y + 10.0, 4.0, 56.0)
                };
                ui.p.fill(bar, 2.0, c.accent);
            }
        }
        draw_drag_ghost(ui, drag);
    }
}

fn results(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut foot = a.cut_bottom(30.0);
    ui.p.fill(rect(foot.x, foot.y, foot.w, 1.0), 0.5, c.line);
    foot.cut_top(6.0);
    // Right power shortcuts in search footer (matching live_audit_v6/11c_search_set.png).
    for (gl, label, act) in [
        (g::POWER, tr("Shut down"), Act::Session(Session::ShutDown)),
        (g::RESTART, tr("Restart"), Act::Session(Session::Restart)),
        (g::MOON, tr("Sleep"), Act::Session(Session::Sleep)),
        (g::LOCK, tr("Lock"), Act::Session(Session::Lock)),
    ] {
        let b = foot.cut_right(30.0).center(26.0, 26.0);
        ui.p.icon(gl, b, 15.5, c.dim);
        ui.spot(b, label, 13.0, act).tip = Some(label.into());
    }
    for (keys, what) in [
        (&["↑", "↓"][..], tr("Choose")),
        (&["↵"][..], tr("Open")),
    ] {
        for key in keys {
            let w = (ui.p.measure(key, 10.5, 600) + 11.0).max(20.0);
            draw_keycap(ui, foot.cut_left(w), key);
            foot.cut_left(4.0);
        }
        foot.cut_left(3.0);
        let w = ui.p.measure(what, 11.5, 400) + 16.0;
        ui.text(what, foot.cut_left(w), 11.5, 400, c.faint);
    }
    a.cut_bottom(10.0);

    if st.results.is_empty() {
        let q = st.draft(Field::Search).trim();
        let title = if q.is_empty() { tr("Nothing found").to_string() } else { tr("Nothing for “{}”").replace("{}", q) };
        ui.empty(a, g::SEARCH, &title, tr("Try another word"));
        return;
    }

    let sel = st.search_selected.min(st.results.len().saturating_sub(1));
    let mut side = a.cut_right((a.w * 0.42).clamp(248.0, 292.0));
    a.cut_right(14.0);
    for (i, h) in st.results.iter().take(ROWS).enumerate() {
        let r = a.cut_top(ROW);
        let q = r.inset(0.0, 1.5);
        if i == sel {
            ui.p.fill(q, 12.0, c.raised);
        }
        // Clicking selects & opens; right-click opens Start app/file context menu.
        let act = if i == sel { Act::Result(i) } else { Act::SearchSelect(i) };
        let s = ui.spot(q, &format!("{}. {}", h.title, h.kind), 12.0, act);
        s.role = Role::Radio(i == sel);
        s.alt = match (&h.act, &h.icon) {
            (Act::Launch(id), _) => Act::Open(What::Menu(Menu::StartApp(id.clone()))),
            (_, IconRef::File(p)) => Act::Open(What::Menu(Menu::File(p.clone()))),
            _ => Act::None,
        };
        let mut r = q.inset(10.0, 0.0);
        ui.picture(&h.icon, r.cut_left(26.0).center(24.0, 24.0));
        r.cut_left(10.0);
        let w = ui.p.measure(h.kind, 11.5, 500) + 8.0;
        ui.right(h.kind, r.cut_right(w), 11.5, 500, c.faint);
        r.cut_right(6.0);
        if h.sub.is_empty() {
            ui.text(&h.title, r, 13.8, 700, c.text);
        } else {
            ui.text(&h.title, rect(r.x, r.y + 4.0, r.w, 18.0), 13.8, 700, c.text);
            ui.text(&h.sub, rect(r.x, r.y + 22.0, r.w, 15.0), 11.5, 500, c.dim);
        }
    }

    let Some(h) = st.results.get(sel) else { return };
    ui.card(side);
    side = side.inset(16.0, 16.0);
    let file = matches!(h.icon, IconRef::File(_));
    let pic = side.cut_top(if file { 70.0 } else { 58.0 });
    match &h.icon {
        IconRef::File(p) => ui.picture(&IconRef::File(format!("preview:{p}")), pic.center(100.0, 66.0)),
        IconRef::Glyph(gl) => {
            let box_r = pic.center(54.0, 54.0);
            ui.p.fill(box_r, 15.0, c.raised);
            ui.p.icon(*gl, box_r, 26.0, c.text);
        }
        i => ui.picture(i, pic.center(54.0, 54.0)),
    }
    side.cut_top(10.0);
    ui.center(&h.title, side.cut_top(24.0), 17.0, 700, c.text);
    ui.center(if h.sub.is_empty() { h.kind } else { &h.sub }, side.cut_top(18.0), 12.2, 500, c.dim);
    side.cut_top(14.0);

    // Primary top action row (e.g. "Copy the result" for Maths/Convert, "Open" for Apps/Panels).
    let is_copy = matches!(h.act, Act::Copy(_));
    let open_lbl = if is_copy { tr("Copy the result") } else { tr("Open") };
    let open_gl = if is_copy { g::COPY } else { g::EXTERNAL };
    let open_row = side.cut_top(36.0);
    ui.p.fill(open_row, 10.0, c.raised);
    let mut or = open_row.inset(11.0, 0.0);
    ui.p.icon(open_gl, or.cut_left(18.0), 16.0, c.text);
    or.cut_left(9.0);
    ui.text(open_lbl, or, 13.2, 700, c.text);
    ui.spot(open_row, open_lbl, 10.0, Act::Result(sel));

    for (gl, l, act) in &h.more {
        if side.h < LINE {
            break;
        }
        side.cut_top(3.0);
        let mut r = side.cut_top(34.0);
        let bad = *gl == g::DELETE;
        ui.spot(r, l, 10.0, act.clone());
        r = r.inset(11.0, 0.0);
        ui.p.icon(*gl, r.cut_left(18.0), 16.0, if bad { c.bad } else { c.dim });
        r.cut_left(9.0);
        if matches!(act, Act::Admin(_)) {
            let ctrl = r.cut_right(32.0).center(32.0, 20.0);
            r.cut_right(6.0);
            draw_keycap(ui, ctrl, "Ctrl");
        }
        ui.text(l, r, 13.0, 600, if bad { c.bad } else { c.text });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumo_core::edit::TextBox;

    #[test]
    fn start_is_compact_by_default_and_resizes_dynamically_on_search() {
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let ctx = Ctx { apps: 8, monitor: 0, w: 1920.0, h: 1080.0 };
        st.cfg.bar.start_pins = Some((0..12).map(|i| format!("app:{i}")).collect());
        st.recent = (0..6).map(|i| (format!("file{i}.txt"), format!("C:\\file{i}.txt"))).collect();

        let compact = size(&st, ctx);
        assert!(compact.1 < 360.0, "default Start must stay minimal/compact, got {compact:?}");

        // Typing with 0 results shrinks smoothly to compact empty state.
        st.drafts.insert(Field::Search, TextBox::new("zzzzzz"));
        let zero = size(&st, ctx);
        assert!(zero.1 < compact.1, "0-result search should shrink cleanly, got {zero:?} vs {compact:?}");

        // Adding search hits grows height dynamically.
        for i in 0..6 {
            st.results.push(Hit {
                title: format!("App {i}"),
                sub: String::new(),
                kind: "App",
                icon: IconRef::Glyph(g::APPS),
                act: Act::None,
                more: vec![],
                score: 100,
            });
        }
        let six = size(&st, ctx);
        assert!(six.1 > zero.1 && six.0 > zero.0, "multi-result search should expand smoothly: {six:?}");
    }
}
