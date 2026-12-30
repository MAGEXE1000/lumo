//! Spaces (`Win+Alt+1..9`), Edit Space (8 presets, interactive monitor preview, 5 tiling layouts,
//! DND & launch toggles), and daily Habits tracker opened from Tools.
use crate::state::*;
use crate::ui::*;
use smooth_compose::{Align, TextStyle};
use smooth_core::color::rgb;
use smooth_core::config::{Space, SpaceApp, SpaceIcon, SpaceLayout};
use smooth_core::i18n::{tr, weekday_short};
use smooth_core::{rect, Rect};

const W: f32 = 398.0;
const EDIT_W: f32 = 398.0;
const PAD: f32 = 16.0;
const SPACE_CARD_H: f32 = 108.0;
const ACTION_CARD_H: f32 = 118.0;
const TEMPLATE_ROW_H: f32 = 56.0;

pub fn space_icon_glyph(icon: SpaceIcon) -> char {
    match icon {
        SpaceIcon::Work => g::SPACE_WORK,
        SpaceIcon::Code => g::CODE,
        SpaceIcon::Study => g::SPACE_STUDY,
        SpaceIcon::Web => g::SPACE_WEB,
        SpaceIcon::Gaming => g::GAME,
        SpaceIcon::Create => g::SPACE_CREATE,
        SpaceIcon::Music => g::SPACE_MUSIC,
        SpaceIcon::Evening => g::MOON,
    }
}

pub fn space_icon_name(icon: SpaceIcon) -> &'static str {
    match icon {
        SpaceIcon::Work => tr("Work"),
        SpaceIcon::Code => tr("Code"),
        SpaceIcon::Study => tr("Study"),
        SpaceIcon::Web => tr("Web"),
        SpaceIcon::Gaming => tr("Gaming"),
        SpaceIcon::Create => tr("Create"),
        SpaceIcon::Music => tr("Music"),
        SpaceIcon::Evening => tr("Evening"),
    }
}

pub fn layout_glyph(layout: SpaceLayout) -> char {
    match layout {
        SpaceLayout::Free => g::LAYOUT_FREE,
        SpaceLayout::Halves => g::LAYOUT_HALVES,
        SpaceLayout::Focus => g::LAYOUT_FOCUS,
        SpaceLayout::Thirds => g::LAYOUT_THIRDS,
        SpaceLayout::Grid => g::LAYOUT_GRID,
    }
}

pub fn layout_name(layout: SpaceLayout) -> &'static str {
    match layout {
        SpaceLayout::Free => tr("Free"),
        SpaceLayout::Halves => tr("Halves"),
        SpaceLayout::Focus => tr("Focus"),
        SpaceLayout::Thirds => tr("Thirds"),
        SpaceLayout::Grid => tr("Grid"),
    }
}

fn draw_keycap(ui: &Ui, r: Rect, label: &str) {
    let c = ui.c;
    ui.p.fill(r, 6.5, c.track);
    ui.center(label, r, 11.0, 600, c.dim);
}

fn draw_space_app_tile(ui: &Ui, app: &SpaceApp, tile: Rect) {
    let c = ui.c;
    let resolved = ui.st.resolve_space_app(app);
    let is_url = resolved.target.starts_with("http://") || resolved.target.starts_with("https://");
    let key = ui.st.cfg.bar.icons.get(&resolved.target).map_or(resolved.target.as_str(), |s| s.as_str());
    let bmp = (!is_url && !key.is_empty()).then(|| ui.st.icon(key)).flatten();
    if let Some(b) = bmp {
        ui.p.image_fit(&b, tile, 1.0);
    } else if is_url {
        let rad = (tile.h * 0.28).clamp(8.0, 12.0);
        ui.p.fill(tile, rad, c.track);
        ui.p.icon(g::GLOBE, tile, (tile.h * 0.56).clamp(14.0, 20.0), c.accent);
    } else {
        let rad = (tile.h * 0.28).clamp(8.0, 12.0);
        ui.p.fill(tile, rad, c.track);
        let name = if resolved.name.trim().is_empty() {
            ui.st.app_name(&resolved.target)
        } else {
            resolved.name.clone()
        };
        let initial: String = name.chars().find(|ch| ch.is_alphanumeric()).unwrap_or('A').to_uppercase().collect();
        ui.center(&initial, tile, (tile.h * 0.45).clamp(13.0, 17.0), 700, c.text);
    }
}

fn available_templates(st: &State) -> Vec<(usize, Space)> {
    st.resolved_space_templates()
        .into_iter()
        .filter(|(_, tpl)| !st.cfg.spaces.items.iter().any(|s| s.name.eq_ignore_ascii_case(&tpl.name)))
        .collect()
}

fn spaces_body_height(st: &State) -> f32 {
    let spaces_h = st.cfg.spaces.items.len() as f32 * SPACE_CARD_H;
    let templates = available_templates(st);
    let tpl_h = if templates.is_empty() {
        0.0
    } else {
        16.0 + 24.0 + templates.len() as f32 * TEMPLATE_ROW_H
    };
    spaces_h + 8.0 + ACTION_CARD_H + tpl_h + 10.0
}

pub fn spaces_size(st: &State, ctx: Ctx) -> (f32, f32) {
    let h = PAD + 36.0 + 12.0 + spaces_body_height(st).min(548.0) + PAD;
    (W, h.min(ctx.h - 24.0))
}

pub fn draw_spaces(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    let mut head = a.cut_top(36.0);
    a.cut_top(12.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Tools));
    head.cut_left(10.0);

    if st.active_space_ref().is_some() {
        let lbl = tr("End space");
        let ew = ui.p.measure(lbl, 12.5, 700).ceil() + 26.0;
        let eb = head.cut_right(ew).center(ew, 30.0);
        ui.p.fill(eb, 15.0, c.accent.alpha(0.20));
        ui.center(lbl, eb, 12.5, 700, c.accent);
        ui.spot(eb, lbl, 15.0, Act::SpaceEnd);
        head.cut_right(8.0);
    }

    ui.enter_heading("spaces:hdr:title", tr("Spaces"), head, 18.5, 700, c.text, Align::Left);
    ui.out.body = Some((a, spaces_body_height(st)));
}

pub fn spaces_body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();

    for (idx, space) in st.cfg.spaces.items.iter().enumerate() {
        let slot = a.cut_top(SPACE_CARD_H);
        let card = slot.inset(0.0, 5.0);
        let active = st.active_space.as_deref() == Some(&space.id);
        let selected = st.selected_space == Some(idx);
        ui.card(card);
        if active || selected {
            ui.p.stroke(card, c.card_radius, if active { 1.6 } else { 1.2 }, c.accent);
        }

        let mut inner = card.inset(16.0, 13.0);
        let mut top = inner.cut_top(28.0);
        let edit_r = top.cut_right(30.0).center(30.0, 30.0);
        top.cut_right(6.0);

        // Full-card hover spot FIRST (100% edge-to-edge card glow, zero cutout seam!),
        // nested circular pencil edit button SECOND (`.rposition` routes pencil clicks cleanly).
        ui.spot(card, &space.name, c.card_radius, Act::SpaceRun(idx)).role = Role::Radio(active);

        ui.p.icon(g::EDIT, edit_r, 16.0, c.dim);
        ui.spot(edit_r, tr("Edit space"), 15.0, Act::SpaceEdit(idx)).tip = Some(tr("Edit space").into());

        // 3 crisp separate keycaps: [Windows] [Alt] [1..9]
        if idx < 9 {
            let num = (idx + 1).to_string();
            let nw = (ui.p.measure(&num, 11.0, 600).ceil() + 12.0).max(22.0);
            let aw = (ui.p.measure("Alt", 11.0, 600).ceil() + 12.0).max(28.0);
            let ww = (ui.p.measure("Windows", 11.0, 600).ceil() + 14.0).max(58.0);
            if top.w > ww + aw + nw + 92.0 {
                let nr = top.cut_right(nw).center(nw, 22.0);
                top.cut_right(4.0);
                let ar = top.cut_right(aw).center(aw, 22.0);
                top.cut_right(4.0);
                let wr = top.cut_right(ww).center(ww, 22.0);
                top.cut_right(8.0);
                draw_keycap(ui, wr, "Windows");
                draw_keycap(ui, ar, "Alt");
                draw_keycap(ui, nr, &num);
            }
        }

        ui.p.icon(space_icon_glyph(space.icon), top.cut_left(24.0), 22.0, if active { c.accent } else { c.text });
        top.cut_left(10.0);
        ui.text(&space.name, top, 15.5, 700, c.text);

        inner.cut_top(10.0);
        let mut apps_row = inner.cut_top(36.0);
        if space.apps.is_empty() {
            ui.text(tr("Click the pencil to pick apps"), apps_row, 12.5, 500, c.faint);
        } else {
            let max_icons = 7usize;
            for app in space.apps.iter().take(max_icons) {
                let tile = apps_row.cut_left(34.0).center(34.0, 34.0);
                draw_space_app_tile(ui, app, tile);
                apps_row.cut_left(8.0);
            }
            if space.apps.len() > max_icons {
                let more = format!("+{}", space.apps.len() - max_icons);
                let badge = apps_row.cut_left(34.0).center(34.0, 34.0);
                ui.p.fill(badge, 10.0, c.track);
                ui.center(&more, badge, 12.0, 700, c.dim);
            }
        }
    }

    a.cut_top(8.0);
    // Grouped action card: "Keep what's open" + "New space".
    let act_card = a.cut_top(ACTION_CARD_H);
    ui.card(act_card);
    let row1 = rect(act_card.x, act_card.y, act_card.w, 58.0);
    let row2 = rect(act_card.x, act_card.y + 59.0, act_card.w, 59.0);
    ui.p.fill(rect(act_card.x + 16.0, act_card.y + 58.5, act_card.w - 32.0, 1.0), 0.0, c.line);

    let open_n = st.open_apps_count;
    let keep_sub = match open_n {
        0 => tr("No apps on screen right now").to_string(),
        1 => tr("The 1 app on screen, right where it is").to_string(),
        n => tr("The {} apps on screen, right where they are").replace("{}", &n.to_string()),
    };
    draw_action_row(ui, row1, g::PIN, tr("Keep what's open"), &keep_sub, Act::SpaceKeepOpen);
    draw_action_row(ui, row2, g::ADD, tr("New space"), tr("You pick its apps"), Act::SpaceNew);

    // "Ready to use" starter templates.
    let templates = available_templates(st);
    if !templates.is_empty() {
        a.cut_top(16.0);
        ui.text(tr("Ready to use"), a.cut_top(24.0).inset(4.0, 0.0), 13.0, 700, c.dim);
        for (orig_idx, tpl) in templates {
            let row = a.cut_top(TEMPLATE_ROW_H).inset(0.0, 3.0);
            ui.card(row);
            ui.spot(row, &tpl.name, c.card_radius, Act::SpaceAddTemplate(orig_idx));
            let mut inner = row.inset(15.0, 0.0);
            ui.p.icon(space_icon_glyph(tpl.icon), inner.cut_left(24.0), 20.0, c.text);
            inner.cut_left(12.0);
            ui.p.icon(g::RIGHT, inner.cut_right(16.0), 15.0, c.dim);
            let sub = if tpl.apps.is_empty() {
                tr("Empty starter").to_string()
            } else {
                tpl.apps
                    .iter()
                    .map(|a| {
                        let n = a.name.trim();
                        if n.is_empty() { st.app_name(&a.target) } else { n.to_string() }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            ui.text(&tpl.name, rect(inner.x, inner.y + 8.0, inner.w, 19.0), 14.5, 700, c.text);
            ui.text(&sub, rect(inner.x, inner.y + 27.0, inner.w, 17.0), 12.0, 500, c.dim);
        }
    }
}

fn draw_action_row(ui: &mut Ui, r: Rect, glyph: char, title: &str, sub: &str, act: Act) {
    let c = ui.c;
    ui.spot(r, title, c.card_radius, act);
    let mut inner = r.inset(16.0, 0.0);
    ui.p.icon(glyph, inner.cut_left(24.0), 20.0, c.text);
    inner.cut_left(12.0);
    ui.p.icon(g::RIGHT, inner.cut_right(16.0), 15.0, c.dim);
    ui.text(title, rect(inner.x, inner.y + 10.0, inner.w, 20.0), 14.5, 700, c.text);
    ui.text(sub, rect(inner.x, inner.y + 30.0, inner.w, 18.0), 12.5, 500, c.dim);
}

// ---------------------------------------------------------------------------
// Edit Space
// ---------------------------------------------------------------------------

fn filtered_picker_apps(st: &State) -> Vec<&smooth_platform::apps::App> {
    let q = st.draft(Field::SpaceApp).trim().to_ascii_lowercase();
    let apps = st.visible_apps();
    if q.is_empty() {
        apps.into_iter().take(12).collect()
    } else {
        apps.into_iter().filter(|a| a.name.to_ascii_lowercase().contains(&q) || a.id.to_ascii_lowercase().contains(&q)).take(12).collect()
    }
}

fn edit_body_height(st: &State) -> f32 {
    let draft_apps = st.space_draft.as_ref().map_or(0, |d| d.apps.len());
    let picker = filtered_picker_apps(st).len().max(1);
    let selected_h = if draft_apps == 0 { 36.0 } else { draft_apps as f32 * 44.0 };
    // 4x2 presets (156) + name (48) + "Where they open" (24 + 190) + 5 layouts (80)
    // + 3 behavior toggles (177) + selected apps + picker input (50) + picker rows
    156.0 + 10.0 + 40.0 + 14.0 + 24.0 + 190.0 + 12.0 + 70.0 + 12.0 + 177.0 + 16.0 + 24.0 + selected_h + 10.0 + 38.0 + 8.0 + picker as f32 * 44.0 + 14.0
}

pub fn edit_space_size(st: &State, ctx: Ctx) -> (f32, f32) {
    let h = PAD + 36.0 + 12.0 + edit_body_height(st).min(520.0) + 12.0 + 40.0 + PAD;
    (EDIT_W, h.min(ctx.h - 24.0))
}

pub fn draw_edit_space(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);

    ui.out.entrance = Some(Entrance::card(0));
    // Header: < Edit space
    let mut head = a.cut_top(36.0);
    a.cut_top(12.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Spaces));
    head.cut_left(10.0);
    ui.enter_heading("editspace:hdr:title", tr("Edit space"), head, 18.5, 700, c.text, Align::Left);

    // Fixed footer: Delete (when editing an existing space) + primary Save button.
    let mut foot = a.cut_bottom(40.0);
    a.cut_bottom(12.0);
    if !st.space_draft_is_new {
        let del_w = ui.p.measure(tr("Delete"), 13.0, 700).ceil() + 34.0;
        let del_r = foot.cut_left(del_w);
        ui.p.fill(del_r, 20.0, c.bad.alpha(0.16));
        ui.center(tr("Delete"), del_r, 13.0, 700, c.bad);
        ui.spot(del_r, tr("Delete"), 20.0, Act::SpaceDraftDelete);
        foot.cut_left(10.0);
    }
    ui.p.fill(foot, 20.0, c.accent);
    ui.center(tr("Save space"), foot, 13.5, 700, c.on_accent);
    ui.spot(foot, tr("Save space"), 20.0, Act::SpaceDraftSave);

    ui.out.body = Some((a, edit_body_height(st)));
}

/// Compute crisp preview pane rectangles inside the miniature monitor bezel.
fn monitor_preview_rects(count: usize, layout: SpaceLayout, area: Rect) -> Vec<Rect> {
    let n = count.clamp(1, 6);
    let gap = 5.0;
    match layout {
        SpaceLayout::Free => {
            let w = (area.w * 0.64).round();
            let h = (area.h * 0.68).round();
            let dx = if n > 1 { ((area.w - w) / (n - 1) as f32).min(24.0) } else { 0.0 };
            let dy = if n > 1 { ((area.h - h) / (n - 1) as f32).min(14.0) } else { 0.0 };
            (0..n).map(|i| rect(area.x + i as f32 * dx, area.y + i as f32 * dy, w, h)).collect()
        }
        SpaceLayout::Halves => {
            let cols = n.min(2);
            let rows = n.div_ceil(cols);
            let cw = (area.w - gap * (cols.saturating_sub(1) as f32)) / cols as f32;
            let rh = (area.h - gap * (rows.saturating_sub(1) as f32)) / rows as f32;
            (0..n)
                .map(|i| rect(area.x + (i % cols) as f32 * (cw + gap), area.y + (i / cols) as f32 * (rh + gap), cw, rh))
                .collect()
        }
        SpaceLayout::Focus => {
            if n == 1 {
                return vec![area];
            }
            let main_w = ((area.w - gap) * 0.62).round();
            let side_w = area.w - main_w - gap;
            let side_n = n - 1;
            let side_h = (area.h - gap * (side_n.saturating_sub(1) as f32)) / side_n as f32;
            let mut v = vec![rect(area.x, area.y, main_w, area.h)];
            for i in 0..side_n {
                v.push(rect(area.x + main_w + gap, area.y + i as f32 * (side_h + gap), side_w, side_h));
            }
            v
        }
        SpaceLayout::Thirds => {
            let cols = n.min(3);
            let rows = n.div_ceil(cols);
            let cw = (area.w - gap * (cols.saturating_sub(1) as f32)) / cols as f32;
            let rh = (area.h - gap * (rows.saturating_sub(1) as f32)) / rows as f32;
            (0..n)
                .map(|i| rect(area.x + (i % cols) as f32 * (cw + gap), area.y + (i / cols) as f32 * (rh + gap), cw, rh))
                .collect()
        }
        SpaceLayout::Grid => {
            let cols = if n <= 1 { 1 } else if n <= 4 { 2 } else { 3 };
            let rows = n.div_ceil(cols);
            let cw = (area.w - gap * (cols.saturating_sub(1) as f32)) / cols as f32;
            let rh = (area.h - gap * (rows.saturating_sub(1) as f32)) / rows as f32;
            (0..n)
                .map(|i| rect(area.x + (i % cols) as f32 * (cw + gap), area.y + (i / cols) as f32 * (rh + gap), cw, rh))
                .collect()
        }
    }
}

pub fn edit_space_body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(draft) = st.space_draft.clone() else { return };
    let mut a = ui.p.area();
    let sel_bg = if c.dark { c.accent.mix(rgb(0x0d1117), 0.72) } else { c.accent.alpha(0.16) };
    let sel_stroke = c.accent.alpha(0.55);

    // 4×2 Icon / Preset selector grid (Work, Code, Study, Web / Gaming, Create, Music, Evening).
    let presets: [[SpaceIcon; 4]; 2] = [
        [SpaceIcon::Work, SpaceIcon::Code, SpaceIcon::Study, SpaceIcon::Web],
        [SpaceIcon::Gaming, SpaceIcon::Create, SpaceIcon::Music, SpaceIcon::Evening],
    ];
    for (ri, row_icons) in presets.iter().enumerate() {
        let row = a.cut_top(74.0);
        for (icon, cell) in row_icons.iter().zip(row.columns(4, 8.0)) {
            let on = draft.icon == *icon;
            let rad = 16.0;
            ui.p.fill(cell, rad, if on { sel_bg } else { c.card });
            if on {
                ui.p.stroke(cell, rad, 1.3, sel_stroke);
            }
            ui.p.icon(space_icon_glyph(*icon), rect(cell.x, cell.y + 12.0, cell.w, 26.0), 22.0, if on { c.text } else { c.dim });
            ui.center(space_icon_name(*icon), rect(cell.x + 3.0, cell.bottom() - 27.0, cell.w - 6.0, 18.0), 12.2, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
            ui.spot(cell, space_icon_name(*icon), rad, Act::SpaceDraftIcon(*icon)).role = Role::Radio(on);
        }
        if ri == 0 {
            a.cut_top(8.0);
        }
    }

    a.cut_top(10.0);
    ui.field(a.cut_top(40.0), Field::SpaceName, tr("Space name"), Some(g::EDIT), 13.5);
    a.cut_top(14.0);

    // "Where they open" interactive monitor preview.
    ui.text(tr("Where they open"), a.cut_top(24.0).inset(2.0, 0.0), 13.0, 700, c.dim);
    let mon_card = a.cut_top(190.0);
    ui.card(mon_card);
    let screen = rect(mon_card.cx() - 122.0, mon_card.y + 14.0, 244.0, 138.0);
    ui.p.fill(screen, 13.0, if c.dark { rgb(0x0a0a0d) } else { c.well });
    ui.p.stroke(screen, 13.0, 1.2, c.line);
    // Miniature dock pill along bottom of monitor bezel.
    ui.p.fill(rect(screen.cx() - 28.0, screen.bottom() - 9.0, 56.0, 4.0), 2.0, c.faint);

    let pane_area = rect(screen.x + 8.0, screen.y + 8.0, screen.w - 16.0, screen.h - 23.0);
    let shown_count = if draft.apps.is_empty() { 2 } else { draft.apps.len().min(6) };
    let panes = monitor_preview_rects(shown_count, draft.layout, pane_area);
    let pane_bg = if c.dark { c.accent.mix(rgb(0x0b1016), 0.80) } else { c.accent.alpha(0.11) };
    for (idx, pane) in panes.into_iter().enumerate() {
        ui.p.fill(pane, 9.0, pane_bg);
        ui.p.stroke(pane, 9.0, 1.2, c.accent.alpha(0.50));
        let badge_side = pane.w.min(pane.h).clamp(24.0, 38.0);
        let badge = pane.center(badge_side, badge_side);
        if let Some(app) = draft.apps.get(idx) {
            draw_space_app_tile(ui, app, badge);
            let label = tr("Swap {}").replace("{}", &app.name);
            ui.spot(pane, &label, 9.0, Act::SpaceDraftSwap(idx)).tip = Some(tr("Click an app to swap it with the next").into());
        } else {
            ui.p.fill(badge, 9.0, c.track);
            ui.center(&(idx + 1).to_string(), badge, 13.0, 700, c.faint);
        }
    }
    ui.center(
        tr("Click an app to swap it with the next"),
        rect(mon_card.x + 12.0, screen.bottom() + 8.0, mon_card.w - 24.0, 20.0),
        12.2,
        500,
        c.dim,
    );

    a.cut_top(12.0);
    // 5-column visual layout tiles: Free, Halves, Focus, Thirds, Grid.
    let layouts = [SpaceLayout::Free, SpaceLayout::Halves, SpaceLayout::Focus, SpaceLayout::Thirds, SpaceLayout::Grid];
    let lrow = a.cut_top(70.0);
    for (layout, cell) in layouts.into_iter().zip(lrow.columns(5, 6.0)) {
        let on = draft.layout == layout;
        let rad = 15.0;
        ui.p.fill(cell, rad, if on { sel_bg } else { c.card });
        if on {
            ui.p.stroke(cell, rad, 1.3, sel_stroke);
        }
        ui.p.icon(layout_glyph(layout), rect(cell.x, cell.y + 10.0, cell.w, 28.0), 22.0, if on { c.text } else { c.dim });
        ui.center(layout_name(layout), rect(cell.x + 2.0, cell.bottom() - 24.0, cell.w - 4.0, 16.0), 11.5, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
        ui.spot(cell, layout_name(layout), rad, Act::SpaceDraftLayout(layout)).role = Role::Radio(on);
    }

    a.cut_top(12.0);
    // Grouped behavior toggles card: "Do not disturb", "All at once", and "Keep other apps open".
    let tog_card = a.cut_top(177.0);
    ui.card(tog_card);
    let r1 = rect(tog_card.x, tog_card.y, tog_card.w, 58.0);
    let r2 = rect(tog_card.x, tog_card.y + 59.0, tog_card.w, 58.0);
    let r3 = rect(tog_card.x, tog_card.y + 118.0, tog_card.w, 59.0);
    ui.p.fill(rect(tog_card.x + 16.0, tog_card.y + 58.5, tog_card.w - 32.0, 1.0), 0.0, c.line);
    ui.p.fill(rect(tog_card.x + 16.0, tog_card.y + 117.5, tog_card.w - 32.0, 1.0), 0.0, c.line);
    draw_toggle_row(ui, r1, g::BELL_OFF, tr("Do not disturb"), tr("Until you end it"), draft.dnd, Act::SpaceDraftDnd);
    draw_toggle_row(ui, r2, g::ZAP, tr("All at once"), tr("Open every app together"), draft.all_at_once, Act::SpaceDraftAllAtOnce);
    draw_toggle_row(ui, r3, g::WINDOW, tr("Keep other apps open"), tr("Minimize other windows when off"), draft.keep_open, Act::SpaceDraftKeepOpen);

    a.cut_top(16.0);
    // Selected apps in this space + picker.
    ui.text(tr("Apps in this space"), a.cut_top(24.0).inset(2.0, 0.0), 13.0, 700, c.dim);
    if draft.apps.is_empty() {
        ui.text(tr("Pick apps below to include in this space"), a.cut_top(36.0).inset(4.0, 0.0), 12.5, 500, c.faint);
    } else {
        let count = draft.apps.len();
        for (idx, app) in draft.apps.iter().enumerate() {
            let row = a.cut_top(44.0).inset(0.0, 2.5);
            ui.card(row);
            let mut inner = row.inset(11.0, 0.0);
            draw_space_app_tile(ui, app, inner.cut_left(28.0).center(26.0, 26.0));
            inner.cut_left(10.0);
            ui.icon_button(inner.cut_right(26.0).center(24.0, 24.0), g::CLOSE, tr("Remove"), Act::SpaceDraftRemoveApp(idx));
            if count > 1 {
                if idx + 1 < count {
                    ui.icon_button(inner.cut_right(24.0).center(22.0, 22.0), g::DOWN, tr("Move down"), Act::SpaceDraftMoveApp(idx, 1));
                }
                if idx > 0 {
                    ui.icon_button(inner.cut_right(24.0).center(22.0, 22.0), g::UP, tr("Move up"), Act::SpaceDraftMoveApp(idx, -1));
                }
                inner.cut_right(4.0);
            }
            ui.text(&app.name, inner, 13.2, 600, c.text);
        }
    }

    a.cut_top(10.0);
    let mut add_bar = a.cut_top(38.0);
    let draft_query = st.draft(Field::SpaceApp).trim();
    if draft_query.starts_with("http://") || draft_query.starts_with("https://") {
        let bw = 64.0;
        let btn = add_bar.cut_right(bw);
        add_bar.cut_right(6.0);
        ui.button(btn, None, tr("Add"), Kind::Primary, Act::Submit(Field::SpaceApp));
    }
    ui.field(add_bar, Field::SpaceApp, tr("Search apps or paste https://…"), Some(g::SEARCH), 12.8);
    a.cut_top(8.0);

    let apps = filtered_picker_apps(st);
    if apps.is_empty() {
        ui.text(tr("Nothing found"), a.cut_top(44.0).inset(6.0, 0.0), 12.5, 500, c.faint);
    } else {
        for app in apps {
            let row = a.cut_top(44.0).inset(0.0, 2.0);
            let in_space = draft.apps.iter().any(|x| x.target.eq_ignore_ascii_case(&app.id));
            ui.p.fill(row, 12.0, if in_space { sel_bg } else { c.card });
            ui.spot(row, &app.name, 12.0, Act::SpaceDraftToggleApp(app.id.clone())).role = Role::Toggle(in_space);
            let mut inner = row.inset(11.0, 0.0);
            ui.picture(&IconRef::App(app.id.clone()), inner.cut_left(28.0).center(26.0, 26.0));
            inner.cut_left(10.0);
            let ind = inner.cut_right(24.0).center(22.0, 22.0);
            if in_space {
                ui.p.circle(ind.cx(), ind.cy(), 11.0, c.accent);
                ui.p.icon(g::CHECK, ind, 12.5, c.on_accent);
            } else {
                ui.p.icon(g::ADD, ind, 16.0, c.dim);
            }
            ui.text(&app.name, inner, 13.2, if in_space { 700 } else { 600 }, c.text);
        }
    }
}

fn draw_toggle_row(ui: &mut Ui, r: Rect, glyph: char, title: &str, sub: &str, on: bool, act: Act) {
    let c = ui.c;
    ui.toggle(r, 14.0, c.card_radius, on, title, act);
    let mut inner = r.inset(16.0, 0.0);
    ui.p.icon(glyph, inner.cut_left(24.0), 20.0, c.text);
    inner.cut_left(12.0);
    inner.cut_right(62.0);
    ui.text(title, rect(inner.x, inner.y + 10.0, inner.w, 20.0), 14.0, 700, c.text);
    ui.text(sub, rect(inner.x, inner.y + 30.0, inner.w, 18.0), 12.2, 500, c.dim);
}

// ---------------------------------------------------------------------------
// Habits (opened from Tools -> Habits card)
// ---------------------------------------------------------------------------

const HABIT_ROW_H: f32 = 68.0;

pub fn habits_size(st: &State, ctx: Ctx) -> (f32, f32) {
    let list_h = if st.habits.is_empty() {
        136.0
    } else {
        (st.habits.len() as f32 * HABIT_ROW_H + 8.0).clamp(110.0, 380.0)
    };
    let h = PAD + 36.0 + 12.0 + 40.0 + 12.0 + list_h + PAD;
    (W, h.min(ctx.h - 24.0))
}

pub fn draw_habits(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);

    ui.out.entrance = Some(Entrance::card(0));
    let mut head = a.cut_top(36.0);
    a.cut_top(12.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Tools));
    head.cut_left(10.0);

    let today = st.today();
    let done_today = st.habits.iter().filter(|h| h.done_on(today)).count();
    if !st.habits.is_empty() {
        let stat = tr("{} today").replace("{}", &format!("{done_today}/{}", st.habits.len()));
        let sw = ui.p.measure(&stat, 12.5, 700) + 8.0;
        ui.enter_text_line("habits:hdr:stat", &stat, head.cut_right(sw), 12.5, 700, if done_today == st.habits.len() { c.good } else { c.dim }, Align::Right, 1);
    }
    ui.enter_heading("habits:hdr:title", tr("Habits"), head, 18.5, 700, c.text, Align::Left);

    // Add-habit bar.
    let mut add_r = a.cut_top(40.0);
    a.cut_top(12.0);
    let plus = add_r.cut_right(40.0).center(36.0, 36.0);
    add_r.cut_right(8.0);
    ui.p.circle(plus.cx(), plus.cy(), 18.0, c.accent);
    ui.p.icon(g::ADD, plus, 17.5, c.on_accent);
    ui.spot(plus, tr("Add habit"), 18.0, Act::Submit(Field::Habit));
    ui.field(add_r, Field::Habit, tr("Add a daily habit…"), Some(g::FLAME), 13.5);

    if st.habits.is_empty() {
        ui.empty(a, g::FLAME, tr("Start a streak"), tr("Add a daily habit above to track your consistency"));
    } else {
        ui.out.body = Some((a, st.habits.len() as f32 * HABIT_ROW_H + 6.0));
    }
}

pub fn habits_body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let today = st.today();

    for habit in &st.habits {
        let row = a.cut_top(HABIT_ROW_H).inset(0.0, 4.0);
        let done = habit.done_on(today);
        let streak = habit.streak(today);
        ui.card(row);
        let mut inner = row.inset(12.0, 0.0);

        let chk_slot = inner.cut_left(30.0);
        let chk = chk_slot.center(22.0, 22.0);
        ui.out.sprites.push(Sprite {
            key: format!("habit:chk:{}", habit.id),
            r: chk,
            draw: Drawn::CheckDot { checked: done, bg: if done { c.good } else { c.faint }, fg: ink_on(c.good) },
            magnify: false,
            delay_ms: 0,
        });
        inner.cut_left(8.0);

        let del_r = inner.cut_right(28.0).center(26.0, 26.0);
        inner.cut_right(6.0);

        // Full-row hover FIRST, nested circular delete button SECOND (zero partial cutout!).
        ui.spot(row, &habit.name, c.card_radius, Act::HabitToggle(habit.id)).role = Role::Toggle(done);
        ui.icon_button(del_r, g::CLOSE, tr("Delete"), Act::HabitDelete(habit.id));

        // Flame streak badge.
        let s_txt = format!("{streak}");
        let sw = (ui.p.measure(&s_txt, 13.0, 700) + 26.0).max(44.0);
        let s_pill = inner.cut_right(sw).center(sw, 26.0);
        ui.p.fill(s_pill, 13.0, if streak > 0 { c.warn.alpha(0.18) } else { c.track });
        let mut sp = s_pill.inset(7.0, 0.0);
        ui.p.icon(g::FLAME, sp.cut_left(14.0), 14.0, if streak > 0 { c.warn } else { c.faint });
        ui.center(&s_txt, sp, 12.5, 700, if streak > 0 { c.warn } else { c.faint });
        inner.cut_right(8.0);

        ui.text(&habit.name, rect(inner.x, inner.y + 8.0, inner.w, 20.0), 14.0, 700, c.text);

        // Mini 7-day completion dots strip below the habit name.
        let strip_y = inner.y + 33.0;
        for d_off in (0..7).rev() {
            let d = today.add(-d_off);
            let col_idx = (6 - d_off) as f32;
            let dx = inner.x + col_idx * 22.0;
            let d_done = habit.done_on(d);
            let dot = rect(dx, strip_y, 17.0, 17.0);
            ui.p.fill(dot, 5.5, if d_done { c.good } else { c.track });
            let wch: String = weekday_short(d.weekday()).chars().take(1).collect();
            ui.p.text(
                &wch,
                dot,
                TextStyle { size: 9.5, weight: 700, align: Align::Center, color: if d_done { ink_on(c.good) } else { c.faint }, wrap: false },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_edit_space_and_habits_fit_common_monitors() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.space_draft = st.cfg.spaces.items.first().cloned();
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (1080.0, 1920.0)] {
            let ctx = Ctx { apps: 8, monitor: 0, w, h };
            for s in [spaces_size(&st, ctx), edit_space_size(&st, ctx), habits_size(&st, ctx)] {
                assert!(s.0 <= w && s.1 <= h - 24.0, "{s:?} on {w}x{h}");
            }
        }
    }

    #[test]
    fn monitor_preview_rects_stay_inside_bezel_for_every_layout() {
        let bezel = rect(0.0, 0.0, 228.0, 115.0);
        for layout in SpaceLayout::ALL {
            for count in 1..=6 {
                let rects = monitor_preview_rects(count, *layout, bezel);
                assert_eq!(rects.len(), count);
                for r in rects {
                    assert!(r.x >= bezel.x - 0.5 && r.right() <= bezel.right() + 0.5, "{layout:?} {r:?}");
                    assert!(r.y >= bezel.y - 0.5 && r.bottom() <= bezel.bottom() + 0.5, "{layout:?} {r:?}");
                    assert!(r.w > 10.0 && r.h > 10.0, "{layout:?} {r:?}");
                }
            }
        }
    }
}
