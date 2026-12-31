//! Quick settings: what the status island grows into, with all 6 Smooth visual looks.
use super::bar::{battery_glyph, net_glyph, percent, volume_glyph};
use crate::state::*;
use crate::ui::*;
use lumo_core::color::{rgb, Color, ColorTheme, Palette};
use lumo_core::config::{PanelLook, ThemePart};
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use lumo_platform::power::Mode;
use std::rc::Rc;

const W: f32 = 388.0;
const PAD: f32 = 16.0;

fn tray(st: &State) -> Vec<usize> {
    st.tray.iter().enumerate().filter(|(_, i)| i.available()).map(|(i, _)| i).collect()
}

fn tray_label(st: &State, i: usize) -> String {
    let tip = &st.tray[i].tip;
    if tip.is_empty() {
        tr("App in the background").to_string()
    } else {
        tip.replace(['\r', '\n'], " ")
    }
}

pub(super) fn toggle_pin(key: String) -> Act {
    Act::Set(Rc::new(move |cfg| cfg.bar.toggle_tray_pin(&key)))
}

pub(super) fn tray_icon(ui: &mut Ui, i: usize, q: Rect) {
    let tip = tray_label(ui.st, i);
    let s = ui.spot(q, &tip, 11.0, Act::Tray(i));
    s.alt = Act::TrayMenu(i);
    s.tip = Some(tip);
    ui.picture(&IconRef::File(format!("tray:{i}")), q.center(16.0, 16.0));
}
fn brightness(st: &State, ctx: Ctx) -> Option<&lumo_platform::power::Screen> {
    st.screens.iter().find(|s| s.monitor == ctx.monitor)
}

pub fn look_meta(l: PanelLook) -> (&'static str, &'static str) {
    match l {
        PanelLook::Smooth => (tr("Original"), tr("The original")),
        PanelLook::Pebbles => (tr("Pebbles"), tr("Big solid shapes, no spare words")),
        PanelLook::Graphite => (tr("Graphite"), tr("Deep greys and notches")),
        PanelLook::Ink => (tr("Ink"), tr("Type, one big number, some air")),
        PanelLook::Glow => (tr("Glow"), tr("Dials you read at a glance")),
        PanelLook::Poster => (tr("Poster"), tr("Big flat color, big numbers")),
    }
}

fn mid_block_height(st: &State) -> f32 {
    if st.mixer {
        (28.0 + session_height(st)).clamp(108.0, 268.0)
    } else if st.cfg.look.panel_look == PanelLook::Smooth {
        196.0
    } else {
        132.0
    }
}

fn wifi_hero_height(st: &State) -> f32 {
    if st.net.wifi.unwrap_or(false) && (st.net.details.is_some() || st.net.networks.iter().any(|w| w.connected)) {
        114.0
    } else {
        0.0
    }
}

fn wifi_other_networks(st: &State) -> Vec<&lumo_platform::net::Wifi> {
    let has_hero = wifi_hero_height(st) > 0.0;
    st.net.networks.iter().filter(|w| !has_hero || !w.connected).collect()
}

#[test]
fn brightness_never_controls_a_different_screen() {
    let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
    let mut st = State::new(Default::default(), look);
    let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
    st.screens.push(lumo_platform::power::Screen { monitor: 2, level: 0.5 });
    assert!(brightness(&st, ctx).is_none());
    st.screens.push(lumo_platform::power::Screen { monitor: 1, level: 0.3 });
    assert_eq!(brightness(&st, ctx).unwrap().level, 0.3);
}

fn caffeine_usb_extra_height(st: &State) -> f32 {
    if st.cfg.look.panel_look != PanelLook::Smooth || st.mixer {
        return 0.0;
    }
    let caf_h = if st.caffeine.active { 76.0 } else { 44.0 };
    let usb_h = if st.usb_drives.is_empty() { 0.0 } else { 42.0 };
    caf_h + 8.0 + usb_h
}

pub fn size(st: &State, ctx: Ctx, q: Quick) -> (f32, f32) {
    let h = match q {
        Quick::Main => {
            let sliders = 1.0 + brightness(st, ctx).is_some() as u8 as f32;
            let mid = mid_block_height(st);
            let extra = caffeine_usb_extra_height(st);
            match st.cfg.look.panel_look {
                PanelLook::Glow => PAD * 2.0 + 146.0 + 10.0 + 2.0 * 54.0 + 6.0 + 10.0 + mid + 10.0 + 38.0,
                PanelLook::Pebbles => PAD * 2.0 + 78.0 + 10.0 + if st.mixer { mid } else { 148.0 } + 10.0 + 68.0 + 10.0 + 38.0,
                PanelLook::Poster => PAD * 2.0 + sliders * 64.0 + 8.0 + 2.0 * 52.0 + 6.0 + 10.0 + mid + 10.0 + 38.0,
                PanelLook::Ink => PAD * 2.0 + 58.0 + 10.0 + 4.0 * 32.0 + 10.0 + sliders * 34.0 + 12.0 + mid + 10.0 + 38.0,
                PanelLook::Graphite => PAD * 2.0 + 74.0 + 10.0 + sliders * 50.0 + 10.0 + mid + 10.0 + 38.0,
                PanelLook::Smooth => PAD * 2.0 + 34.0 + 10.0 + 2.0 * 56.0 + 8.0 + 12.0 + mid + 12.0 + extra + sliders * 54.0 + 6.0 + 38.0,
            }
        }
        Quick::Look => 644.0,
        Quick::Wifi => {
            let hero = wifi_hero_height(st);
            let others = wifi_other_networks(st).len();
            let ask = st.wifi_ask.is_some() as u8 as f32 * 48.0;
            if !st.net.wifi.unwrap_or(false) || (hero == 0.0 && others == 0) {
                286.0
            } else {
                let hero_block = if hero > 0.0 { hero + 12.0 } else { 0.0 };
                let list_block = if others > 0 { (others as f32 * 48.0 + 12.0 + ask).min(296.0) } else { 44.0 };
                (PAD * 2.0 + 50.0 + hero_block + list_block + 12.0 + 62.0).clamp(340.0, 588.0)
            }
        }
        Quick::Bluetooth => {
            let n = st.net.devices.len();
            if !st.net.bluetooth.unwrap_or(false) || n == 0 {
                256.0
            } else {
                let conn = st.net.devices.iter().filter(|d| d.connected).count();
                let heads = (conn > 0) as u8 + (conn < n) as u8;
                (PAD * 2.0 + 50.0 + 46.0 + n as f32 * 56.0 + heads as f32 * 24.0 + 8.0).clamp(280.0, 470.0)
            }
        }
        Quick::Tray => (PAD * 2.0 + 48.0 + tray(st).len().max(1) as f32 * 46.0).min(500.0),
        Quick::Sound => (PAD * 2.0 + 48.0 + 28.0 + st.sound.devices.len() as f32 * 48.0 + 44.0 + session_height(st)).min(620.0),
        Quick::Power => {
            let bright = if brightness(st, ctx).is_some() { 48.0 + 12.0 } else { 0.0 };
            PAD * 2.0 + 50.0 + 96.0 + 12.0 + bright + 120.0 + 12.0 + 158.0
        }
    };
    (W, h.min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui, q: Quick) {
    let a = ui.p.area().inset(PAD, PAD);
    match q {
        Quick::Main => main(ui, a),
        Quick::Look => look_picker(ui, a),
        Quick::Tray => {
            let mut a = a;
            head(ui, &mut a, tr("Show on the bar"), None);
            let n = tray(ui.st).len();
            if n == 0 {
                ui.center(tr("No tray icons"), a, 13.0, 400, ui.c.dim);
            } else {
                ui.out.body = Some((a, n as f32 * 46.0));
            }
        }
        Quick::Wifi => wifi(ui, a),
        Quick::Bluetooth => bluetooth(ui, a),
        Quick::Sound => {
            let mut a = a;
            head(ui, &mut a, tr("Sound"), None);
            let st = ui.st;
            ui.out.body = Some((a, 28.0 + st.sound.devices.len() as f32 * 44.0 + 44.0 + session_height(st)));
        }
        Quick::Power => power(ui, a),
    }
}

fn head(ui: &mut Ui, a: &mut Rect, title: &str, switch: Option<(bool, Act)>) {
    ui.out.entrance = Some(Entrance::card(0));
    let mut h = a.cut_top(38.0);
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);
    let back = h.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, ui.c.card);
    ui.p.icon(g::LEFT, back, 16.5, ui.c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Quick(Quick::Main))).tip = Some(tr("Back").into());
    h.cut_left(10.0);
    if let Some((on, act)) = switch {
        ui.toggle(h.cut_right(50.0), 0.0, 13.0, on, title, act);
        h.cut_right(8.0);
    }
    // Paint directly in the header chrome on the exact vertical center of `back` so the `<` circle
    // and title are locked to the same horizontal axis with zero stagger drift.
    ui.text(title, h, 18.0, 700, ui.c.text);
}

/// Returns `(glyph, title, subtitle, is_on, primary_enter_act, alt_toggle_act)`.
/// Clicking anywhere on the Wi-Fi card enters the Wi-Fi section (toggle lives inside Wi-Fi).
fn wifi_info(st: &State) -> (char, &'static str, String, bool, Act, Option<Act>) {
    let n = &st.net;
    let name = if n.name.is_empty() { tr("Not connected").to_string() } else { n.name.clone() };
    match n.wifi {
        Some(on) if n.wireless || n.name.is_empty() => (
            if on { net_glyph(st) } else { g::WIFI[0] },
            "Wi-Fi",
            if on { name } else { tr("Off").to_string() },
            on,
            Act::Open(What::Quick(Quick::Wifi)),
            Some(Act::Wifi(!on)),
        ),
        w => (
            net_glyph(st),
            tr("Network"),
            name,
            n.online,
            if w.is_some() { Act::Open(What::Quick(Quick::Wifi)) } else { Act::Url("ms-settings:network".into()) },
            None,
        ),
    }
}

/// Returns `(glyph, title, subtitle, is_on, primary_enter_act, alt_toggle_act)`.
/// Clicking anywhere on the Bluetooth card enters the Bluetooth section (toggle lives inside Bluetooth).
fn bt_info(st: &State) -> (char, &'static str, String, bool, Act, Option<Act>) {
    let n = &st.net;
    let bt = n.bluetooth.unwrap_or(false);
    let sub = match n.devices.iter().find(|d| d.connected) {
        _ if n.bluetooth.is_none() => tr("Not available").to_string(),
        _ if !bt => tr("Off").to_string(),
        Some(d) => match d.battery {
            Some(b) => format!("{} · {}", d.name, lumo_core::i18n::percent(b)),
            None => d.name.clone(),
        },
        None => tr("On").to_string(),
    };
    let enter = if n.bluetooth.is_some() {
        Act::Open(What::Quick(Quick::Bluetooth))
    } else {
        Act::Url("ms-settings:bluetooth".into())
    };
    (g::BLUETOOTH, "Bluetooth", sub, bt, enter, n.bluetooth.map(|on| Act::Bluetooth(!on)))
}

/// Stacked Smooth full-width connectivity card: ENTIRE card opens the Wi-Fi / Bluetooth section.
#[allow(clippy::too_many_arguments)]
fn conn_row(ui: &mut Ui, r: Rect, glyph: char, title: &str, sub: &str, on: bool, badge: Color, enter: Act, alt_toggle: Option<Act>) {
    let c = ui.c;
    let q = c.card_radius;
    ui.p.fill(r, q, c.card);
    if c.pack == lumo_core::color::Pack::Ink {
        ui.p.stroke(r, q, 1.0, c.line);
    }
    let s = ui.spot(r, &format!("{title}: {sub}"), q, enter);
    if let Some(alt) = alt_toggle {
        s.alt = alt;
    }
    let mut a = r.inset(12.0, 0.0);
    let i = a.cut_left(36.0).center(36.0, 36.0);
    ui.p.circle(i.cx(), i.cy(), 18.0, if on { badge } else { c.track });
    let ink = if on { ink_on(badge) } else { c.text };
    ui.p.icon(glyph, i, 19.0, ink);
    a.cut_left(12.0);
    let chev = a.cut_right(22.0);
    ui.p.icon(g::RIGHT, chev, 15.0, c.dim);
    ui.text(title, rect(a.x, a.cy() - 18.0, a.w, 19.0), 14.0, 700, c.text);
    ui.text(sub, rect(a.x, a.cy() + 1.0, a.w, 17.0), 12.0, 500, c.dim);
}

fn small(ui: &mut Ui, r: Rect, glyph: char, label: &str, on: Option<bool>, act: Act) {
    let c = ui.c;
    let lit = on == Some(true);
    let q = (c.card_radius - 1.0).max(11.0);
    ui.p.fill(r, q, if lit { c.accent } else { c.card });
    if !lit && c.pack == lumo_core::color::Pack::Ink {
        ui.p.stroke(r, q, 1.0, c.line);
    }
    ui.p.icon(glyph, rect(r.x, r.y + 9.0, r.w, 26.0), 19.5, if lit { c.on_accent } else { c.text });
    ui.center(label, rect(r.x + 3.0, r.bottom() - 22.0, r.w - 6.0, 16.0), 11.2, 600, if lit { c.on_accent } else { c.dim });
    let s = ui.spot(r, label, q, act);
    if let Some(v) = on {
        s.role = Role::Toggle(v);
    }
}

/// Thick high-contrast white capsule slider with embedded readout & optional trailing action tile.
#[allow(clippy::too_many_arguments)]
fn contrast_slider(ui: &mut Ui, mut r: Rect, value: f32, glyph: char, label: &str, slide: Slide, btn: Option<(char, &str, Act, bool)>) {
    let c = ui.c;
    let btn_r = (r.h * 0.42).clamp(14.0, 20.0);
    if let Some((gl, tip, act, active)) = btn {
        let b = r.cut_right(r.h);
        r.cut_right(8.0);
        ui.p.fill(b, btn_r, if active { c.accent } else { c.card });
        let isz = if gl == g::POWER_BATTERY { 21.5 } else { 19.5 };
        ui.p.icon(gl, b, isz, if active { c.on_accent } else { c.text });
        let s = ui.spot(b, tip, btn_r, act);
        s.role = Role::Toggle(active);
        s.tip = Some(tip.into());
    }
    let v = value.clamp(0.0, 1.0);
    let num = format!("{}", (v * 100.0).round() as u32);
    ui.capsule_slider(r, v, glyph, &num, label, slide);
}

/// Graphite 24-segment notched LED slider.
fn notched_slider(ui: &mut Ui, r: Rect, value: f32, title: &str, accent: Color, slide: Slide) {
    let c = ui.c;
    let v = value.clamp(0.0, 1.0);
    let mut a = r;
    let mut head = a.cut_top(18.0);
    ui.right(&format!("{}", (v * 100.0).round() as u32), head.cut_right(36.0), 12.0, 600, c.text);
    ui.text(title, head, 12.0, 600, c.dim);
    let bar = a.cut_top(22.0);
    let segs = 24usize;
    let lit = (v * segs as f32).round() as usize;
    let gap = 3.0;
    let sw = (bar.w - (segs as f32 - 1.0) * gap) / segs as f32;
    for i in 0..segs {
        let sx = bar.x + i as f32 * (sw + gap);
        ui.p.fill(rect(sx, bar.y + 2.0, sw.max(2.0), bar.h - 4.0), 2.0, if i < lit { accent } else { c.track });
    }
    let s = ui.spot(bar, title, 4.0, Act::Slide(slide));
    s.role = Role::Slider;
    s.glow = None;
    s.value = v;
}

/// Glow giant circular arc dial (draggable horizontally to scrub).
fn glow_dial(ui: &mut Ui, r: Rect, value: f32, glyph: char, label: &str, accent: Color, slide: Slide) {
    let c = ui.c;
    let v = value.clamp(0.0, 1.0);
    let cx = r.cx();
    let cy = r.y + 56.0;
    let rad = 44.0;
    // Open-bottom 270-degree dial arc (0.625 -> 1.0 and 0.0 -> 0.375, or clean full arc from top).
    ui.p.ring(cx, cy, rad, 6.5, v, accent, c.track);
    ui.center(&format!("{}", (v * 100.0).round() as u32), rect(r.x, cy - 22.0, r.w, 30.0), 26.0, 700, c.text);
    ui.p.icon(glyph, rect(r.x, cy + 12.0, r.w, 18.0), 13.5, c.dim);
    ui.center(label, rect(r.x, r.bottom() - 22.0, r.w, 18.0), 12.0, 500, c.dim);
    let s = ui.spot(r, label, 18.0, Act::Slide(slide));
    s.role = Role::Slider;
    s.glow = None;
    s.value = v;
}

#[allow(dead_code)]
pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Efficiency => tr("Efficiency"),
        Mode::Balanced => tr("Balanced"),
        Mode::Performance => tr("Performance"),
    }
}

fn main(ui: &mut Ui, mut a: Rect) {
    ui.out.entrance = Some(Entrance::card(0));
    // Always reserve the bottom footer first so Look | Settings is mathematically impossible to clip.
    let foot = a.cut_bottom(38.0);
    ui.section_break(a.bottom() - 3.0);
    a.cut_bottom(6.0);
    match ui.st.cfg.look.panel_look {
        PanelLook::Smooth => main_smooth(ui, &mut a),
        PanelLook::Pebbles => main_pebbles(ui, &mut a),
        PanelLook::Graphite => main_graphite(ui, &mut a),
        PanelLook::Ink => main_ink(ui, &mut a),
        PanelLook::Glow => main_glow(ui, &mut a),
        PanelLook::Poster => main_poster(ui, &mut a),
    }
    tray_and_footer(ui, foot);
}

fn main_smooth(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    // Top status header: strictly NON-clickable battery % + Charging/On battery + pill indicator.
    let mut top = a.cut_top(34.0);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);
    if let Some(b) = &st.battery {
        let pct_col = if b.charging {
            c.good
        } else if b.percent <= 15 && !b.plugged {
            c.bad
        } else {
            c.text
        };
        ui.enter_heading("quick:hdr:pct", lumo_core::i18n::percent(b.percent), top.cut_left(84.0), 21.0, 700, pct_col, lumo_compose::Align::Left);
        let pill = top.cut_right(30.0);
        draw_battery_pill(ui.p, &c, b, rect(pill.x + 1.0, pill.cy() - 7.0, 28.0, 14.0));
        let sub = if b.charging { tr("Charging") } else if b.plugged { tr("Plugged in") } else { tr("On battery") };
        ui.enter_text_line("quick:hdr:sub", sub, top.inset(6.0, 0.0), 12.5, 600, if b.charging { c.good } else { c.dim }, lumo_compose::Align::Right, 1);
    } else {
        let name = if st.net.name.is_empty() { tr("Quick settings") } else { &st.net.name };
        ui.enter_heading("quick:hdr:name", name, top.cut_left(220.0), 16.5, 700, c.text, lumo_compose::Align::Left);
    }

    // Stacked Wi-Fi & Bluetooth cards (entire card enters section; follows active theme cleanly).
    let (wg, wt, ws, won, wa, wm) = wifi_info(st);
    conn_row(ui, a.cut_top(56.0), wg, wt, &ws, won, c.accent, wa, wm);
    a.cut_top(8.0);
    let (bg, bt, bs, bon, ba, bm) = bt_info(st);
    conn_row(ui, a.cut_top(56.0), bg, bt, &bs, bon, c.accent, ba, bm);
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);

    // Clean 2×4 quick-toggle grid OR smoothly-resized Volume Mixer when st.mixer is active.
    // Reserve space for Caffeine, optional USB Safe-Eject, and sliders below so nothing clips!
    let has_bright = brightness(st, ui.ctx).is_some();
    let extra = caffeine_usb_extra_height(st);
    let sliders_need = if has_bright { 46.0 + 8.0 + 46.0 + 8.0 } else { 46.0 + 8.0 };
    let mid_h = mid_block_height(st).min((a.h - sliders_need - extra - 10.0).max(96.0));
    tiles_or_mixer(ui, a.cut_top(mid_h));
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);

    // Sleek Keep Awake (Caffeine) card + optional compact USB Safe-Eject row.
    if !st.mixer {
        draw_caffeine_card(ui, a);
        if !st.usb_drives.is_empty() {
            draw_quick_usb_bar(ui, a);
        }
    }

    // Thick white-fill capsule sliders (46 DIP) with trailing rounded action buttons.
    let vol = if st.sound.muted { 0.0 } else { st.sound.volume };
    contrast_slider(
        ui,
        a.cut_top(46.0),
        vol,
        volume_glyph(st),
        tr("Volume"),
        Slide::Volume,
        Some((g::HEADPHONES, tr("Sound"), Act::Open(What::Quick(Quick::Sound)), false)),
    );
    a.cut_top(8.0);
    if let Some(s) = brightness(st, ui.ctx) {
        contrast_slider(
            ui,
            a.cut_top(46.0),
            s.level,
            g::SUN,
            tr("Brightness"),
            Slide::Brightness(s.monitor),
            Some((g::POWER_BATTERY, tr("Power"), Act::Open(What::Quick(Quick::Power)), false)),
        );
    }
}

fn draw_caffeine_card(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let active = st.caffeine.active;
    let h = if active { 76.0 } else { 44.0 };
    let card = a.cut_top(h);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    ui.card(card);

    let mut inner = card.inset(12.0, 7.0);
    let mut top = inner.cut_top(30.0);
    let next_act = if active { Act::CaffeineSet(None) } else { Act::CaffeineSet(Some(0)) };

    // Full top-row click spot FIRST, toggle switch visually right-aligned.
    ui.spot(rect(card.x, card.y, card.w, 44.0), tr("Keep awake"), c.card_radius, next_act).role = Role::Toggle(active);

    let tog = top.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(tog, active, &c, true);
    top.cut_right(8.0);

    let ic = top.cut_left(22.0);
    ui.p.icon(g::COFFEE, ic, 16.5, if active { c.warn } else { c.dim });
    top.cut_left(8.0);

    let status = if active {
        if st.caffeine.label.is_empty() { tr("Until closed").to_string() } else { st.caffeine.label.clone() }
    } else {
        tr("Off").to_string()
    };
    let sw = ui.p.measure(&status, 11.4, 600).ceil() + 6.0;
    ui.right(&status, top.cut_right(sw.min(top.w * 0.45)), 11.4, 600, if active { c.warn } else { c.dim });
    top.cut_right(6.0);
    ui.text(tr("Keep awake"), top, 13.0, 700, c.text);

    if active {
        inner.cut_top(6.0);
        let mut row = inner.cut_top(24.0);
        let off_lbl = tr("Off");
        let off_w = (ui.p.measure(off_lbl, 11.0, 700).ceil() + 18.0).clamp(54.0, 110.0);
        let off_cell = row.cut_left(off_w);
        row.cut_left(5.0);
        let rest = row.columns(4, 5.0);
        let cells = [off_cell, rest[0], rest[1], rest[2], rest[3]];
        let opts: [(&str, Option<u32>); 5] = [
            (off_lbl, None),
            ("30m", Some(30)),
            ("1h", Some(60)),
            ("2h", Some(120)),
            ("∞", Some(0)),
        ];
        for ((lbl, mins), cell) in opts.into_iter().zip(cells) {
            let sel = match mins {
                None => false,
                Some(0) => st.caffeine.until.is_none(),
                Some(m) => {
                    st.caffeine.label.contains(&format!("{m}m"))
                        || (m == 60 && st.caffeine.label.contains("1h"))
                        || (m == 120 && st.caffeine.label.contains("2h"))
                }
            };
            ui.p.fill(cell, 11.0, if sel { c.warn } else { c.well });
            ui.center(lbl, cell, 11.0, 700, if sel { ink_on(c.warn) } else { c.dim });
            ui.spot(cell, lbl, 11.0, Act::CaffeineSet(mins)).role = Role::Radio(sel);
        }
    }
}

fn draw_quick_usb_bar(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let Some(drv) = st.usb_drives.first() else { return };
    let bar = a.cut_top(34.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    ui.card(bar);
    let mut inner = bar.inset(12.0, 0.0);
    let eject_lbl = tr("Eject");
    let ew = (ui.p.measure(eject_lbl, 11.4, 700).ceil() + 40.0).max(74.0);
    let eb = inner.cut_right(ew).center(ew, 24.0);
    ui.p.fill(eb, 12.0, c.raised);
    ui.p.stroke(eb, 12.0, 1.0, c.line);
    let mut ei = eb.inset(8.0, 0.0);
    ui.p.icon(g::EJECT, ei.cut_left(13.0), 12.0, c.text);
    ei.cut_left(4.0);
    ui.text(eject_lbl, ei, 11.4, 700, c.text);
    ui.spot(eb, eject_lbl, 12.0, Act::UsbEject(drv.letter));
    inner.cut_right(8.0);

    ui.p.icon(g::USB_DRIVE, inner.cut_left(18.0), 15.0, c.accent);
    inner.cut_left(7.0);
    let name = if drv.label.is_empty() {
        format!("{}:", drv.letter)
    } else {
        format!("{} ({}:)", drv.label, drv.letter)
    };
    ui.text(&super::ai::fit_line(ui, &name, inner.w, 12.2, 600), inner, 12.2, 600, c.text);
}

fn main_glow(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let violet = rgb(0xa78bfa);
    // Dual glowing circular arc dials inside a single sleek card!
    let dial_card = a.cut_top(146.0);
    a.cut_top(10.0);
    ui.card(dial_card);
    let cols = dial_card.inset(10.0, 8.0).columns(2, 10.0);
    let vol = if st.sound.muted { 0.0 } else { st.sound.volume };
    glow_dial(ui, cols[0], vol, volume_glyph(st), tr("Sound"), violet, Slide::Volume);
    if let Some(s) = brightness(st, ui.ctx) {
        glow_dial(ui, cols[1], s.level, g::SUN, tr("Brightness"), violet, Slide::Brightness(s.monitor));
    } else if let Some(b) = &st.battery {
        let r = cols[1];
        ui.p.ring(r.cx(), r.y + 56.0, 44.0, 6.5, b.percent as f32 / 100.0, c.good, c.track);
        ui.center(&format!("{}", b.percent), rect(r.x, r.y + 34.0, r.w, 30.0), 26.0, 700, c.text);
        ui.p.icon(battery_glyph(b), rect(r.x, r.y + 68.0, r.w, 18.0), 14.0, c.dim);
        ui.center(tr("Power"), rect(r.x, r.bottom() - 22.0, r.w, 18.0), 12.0, 500, c.dim);
        ui.spot(r, tr("Power"), 18.0, Act::Open(What::Quick(Quick::Power)));
    } else {
        glow_dial(ui, cols[1], st.stats.cpu, g::CPU, tr("Processor"), violet, Slide::Volume);
    }

    let (wg, wt, ws, won, wa, wm) = wifi_info(st);
    conn_row(ui, a.cut_top(54.0), wg, wt, &ws, won, violet, wa, wm);
    a.cut_top(6.0);
    let (bg, bt, bs, bon, ba, bm) = bt_info(st);
    conn_row(ui, a.cut_top(54.0), bg, bt, &bs, bon, violet, ba, bm);
    a.cut_top(10.0);

    tiles_or_mixer(ui, a.cut_top(mid_block_height(st)));
    a.cut_top(10.0);
}

fn main_pebbles(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    // Top 2 huge solid color pebble blocks for Wi-Fi (sky blue) and Bluetooth (violet).
    let top = a.cut_top(78.0).columns(2, 10.0);
    a.cut_top(10.0);
    let (wg, wt, ws, won, wa, wm) = wifi_info(st);
    let (bg, bt, bs, bon, ba, bm) = bt_info(st);
    for (r, (gl, title, sub, on, col, act, more)) in top.into_iter().zip([
        (wg, wt, ws, won, rgb(0x38bdf8), wa, wm),
        (bg, bt, bs, bon, rgb(0x8b5cf6), ba, bm),
    ]) {
        ui.p.fill(r, 20.0, if on { col } else { c.card });
        let ink = if on { ink_on(col) } else { c.text };
        let sub_ink = if on { ink.alpha(0.76) } else { c.dim };
        ui.p.icon(gl, rect(r.x + 12.0, r.y + 10.0, 22.0, 22.0), 19.0, ink);
        ui.text(title, rect(r.x + 14.0, r.bottom() - 40.0, r.w - 28.0, 19.0), 14.0, 700, ink);
        ui.text(&sub, rect(r.x + 14.0, r.bottom() - 21.0, r.w - 28.0, 15.0), 11.5, 500, sub_ink);
        let s = ui.spot(r, title, 20.0, act);
        s.role = Role::Toggle(on);
        if let Some(m) = more {
            s.alt = m;
        }
    }

    // Middle: chunky white-fill sliders + circular pebble action dots (or mixer).
    let mid = a.cut_top(if st.mixer { mid_block_height(st) } else { 148.0 });
    a.cut_top(10.0);
    if st.mixer {
        tiles_or_mixer(ui, mid);
    } else {
        let cols = mid.columns(2, 10.0);
        // Left: stacked chunky sliders.
        let mut left = cols[0];
        let vol = if st.sound.muted { 0.0 } else { st.sound.volume };
        contrast_slider(ui, left.cut_top(68.0), vol, volume_glyph(st), tr("Volume"), Slide::Volume, None);
        left.cut_top(12.0);
        if let Some(s) = brightness(st, ui.ctx) {
            contrast_slider(ui, left.cut_top(68.0), s.level, g::SUN, tr("Brightness"), Slide::Brightness(s.monitor), None);
        } else {
            let b = left.cut_top(68.0);
            ui.p.fill(b, 20.0, c.good);
            ui.center(tr("Sound"), b, 14.0, 700, ink_on(c.good));
            ui.spot(b, tr("Sound"), 20.0, Act::Open(What::Quick(Quick::Sound)));
        }
        // Right: 2x2 circular pebbles.
        let mut right = cols[1];
        let focus = st.timer.as_ref().is_some_and(|t| t.focus);
        let r1 = right.cut_top(68.0).columns(2, 10.0);
        right.cut_top(12.0);
        let r2 = right.cut_top(68.0).columns(2, 10.0);
        let pebbles: [(Rect, char, &str, Option<bool>, Act); 4] = [
            (r1[0], g::BELL, tr("Quiet"), Some(st.cfg.alerts.do_not_disturb), Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true))),
            (r1[1], g::FOCUS, tr("Focus"), Some(focus), if focus { Act::TimerStop } else { Act::Focus }),
            (r2[0], g::PICTURE, tr("Screenshot"), None, Act::Url("ms-screenclip:".into())),
            (r2[1], g::LOCK, tr("Lock"), None, Act::Session(Session::Lock)),
        ];
        for (cell, gl, label, on, act) in pebbles {
            let lit = on == Some(true);
            let q = cell.center(64.0, 64.0);
            ui.p.circle(q.cx(), q.cy(), 32.0, if lit { c.good } else { c.card });
            ui.p.icon(gl, q, 20.0, if lit { ink_on(c.good) } else { c.text });
            ui.spot(q, label, 32.0, act).tip = Some(label.into());
        }
    }

    // Bottom quick pebble pills row (Battery green circle + Sound + Mixer + Power).
    let bot = a.cut_top(68.0).columns(4, 10.0);
    a.cut_top(10.0);
    let bat_txt = st.battery.map_or(tr("Power").to_string(), |b| format!("{}", b.percent));
    ui.p.fill(bot[0], 20.0, c.good);
    ui.center(&bat_txt, bot[0], 17.0, 700, ink_on(c.good));
    ui.spot(bot[0], tr("Power"), 20.0, Act::Open(What::Quick(Quick::Power)));
    small(ui, bot[1], g::HEADPHONES, tr("Sound"), Some(st.mixer), Act::Mixer);
    small(ui, bot[2], g::PICKER, tr("Colour picker"), None, Act::ColorPicker);
    small(ui, bot[3], g::BRUSH, if c.dark { tr("Dark") } else { tr("Light") }, Some(c.dark), {
        let dark = c.dark;
        Act::Set(Rc::new(move |c| c.look.theme = if dark { lumo_core::config::Theme::Light } else { lumo_core::config::Theme::Dark }))
    });
}

fn main_graphite(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let lime = rgb(0xc5f842);
    // Top 2 vivid lime-accent connectivity cards.
    let top = a.cut_top(74.0).columns(2, 8.0);
    a.cut_top(10.0);
    let (wg, wt, ws, won, wa, wm) = wifi_info(st);
    let (bg, bt, bs, bon, ba, bm) = bt_info(st);
    for (r, (gl, title, sub, on, act, more)) in top.into_iter().zip([(wg, wt, ws, won, wa, wm), (bg, bt, bs, bon, ba, bm)]) {
        ui.p.fill(r, 15.0, if on { lime } else { c.card });
        let ink = if on { rgb(0x0b0b0e) } else { c.text };
        let sub_ink = if on { rgb(0x222618) } else { c.dim };
        ui.p.icon(gl, rect(r.x + 10.0, r.y + 8.0, 20.0, 20.0), 15.5, ink);
        ui.text(title, rect(r.x + 12.0, r.bottom() - 38.0, r.w - 24.0, 18.0), 13.5, 700, ink);
        ui.text(&sub, rect(r.x + 12.0, r.bottom() - 20.0, r.w - 24.0, 15.0), 11.0, 500, sub_ink);
        let s = ui.spot(r, title, 15.0, act);
        s.role = Role::Toggle(on);
        if let Some(m) = more {
            s.alt = m;
        }
    }

    // 24-segment notched LED sliders.
    let vol = if st.sound.muted { 0.0 } else { st.sound.volume };
    notched_slider(ui, a.cut_top(42.0), vol, tr("Sound"), lime, Slide::Volume);
    a.cut_top(8.0);
    if let Some(s) = brightness(st, ui.ctx) {
        notched_slider(ui, a.cut_top(42.0), s.level, tr("Brightness"), lime, Slide::Brightness(s.monitor));
        a.cut_top(8.0);
    }
    a.cut_top(2.0);
    tiles_or_mixer(ui, a.cut_top(mid_block_height(st)));
    a.cut_top(10.0);
}

fn main_ink(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    // Editorial big number header.
    let top = a.cut_top(58.0);
    a.cut_top(10.0);
    let (big_num, big_sub) = match &st.battery {
        Some(b) => (lumo_core::i18n::percent(b.percent), if b.charging { tr("Charging") } else { tr("On battery") }),
        None => (percent(if st.sound.muted { 0.0 } else { st.sound.volume }), tr("Volume")),
    };
    ui.text(&big_num, rect(top.x + 2.0, top.y, top.w, 40.0), 34.0, 300, c.text);
    ui.text(big_sub, rect(top.x + 4.0, top.y + 40.0, top.w, 16.0), 11.5, 400, c.faint);

    // Typography-only clean rows.
    let (_, wt, ws, won, wa, _) = wifi_info(st);
    let (_, bt, bs, bon, ba, _) = bt_info(st);
    let focus = st.timer.as_ref().is_some_and(|t| t.focus);
    let rows: [(&str, String, bool, Act); 4] = [
        (wt, ws, won, wa),
        (bt, bs, bon, ba),
        (tr("Quiet"), if st.cfg.alerts.do_not_disturb { tr("On").into() } else { tr("Off").into() }, st.cfg.alerts.do_not_disturb, Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true))),
        (tr("Focus"), if focus { tr("On").into() } else { tr("Off").into() }, focus, if focus { Act::TimerStop } else { Act::Focus }),
    ];
    for (label, val, on, act) in rows {
        let mut r = a.cut_top(32.0);
        ui.right(&val, r.cut_right(140.0), 12.5, 500, if on { c.accent } else { c.faint });
        ui.text(label, r, 13.5, if on { 600 } else { 400 }, if on { c.text } else { c.dim });
        ui.spot(rect(a.x, r.y, a.w, r.h), label, 8.0, act).role = Role::Toggle(on);
    }
    a.cut_top(10.0);

    // Hairline sliders.
    let hairline = |ui: &mut Ui, mut r: Rect, v: f32, gl: char, label: &str, slide: Slide| {
        let v = v.clamp(0.0, 1.0);
        ui.p.icon(gl, r.cut_left(24.0), 14.0, c.dim);
        ui.right(&format!("{}", (v * 100.0).round() as u32), r.cut_right(34.0), 12.0, 600, c.dim);
        let line = r.inset(6.0, 0.0);
        let bar = rect(line.x, line.cy() - 1.0, line.w, 2.0);
        ui.p.fill(bar, 1.0, c.track);
        ui.p.fill(rect(bar.x, bar.y, bar.w * v, 2.0), 1.0, c.text);
        ui.p.circle(bar.x + bar.w * v, bar.cy(), 5.0, c.text);
        let s = ui.spot(line, label, 0.0, Act::Slide(slide));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    };
    let vol = if st.sound.muted { 0.0 } else { st.sound.volume };
    hairline(ui, a.cut_top(34.0), vol, volume_glyph(st), tr("Volume"), Slide::Volume);
    if let Some(s) = brightness(st, ui.ctx) {
        hairline(ui, a.cut_top(34.0), s.level, g::SUN, tr("Brightness"), Slide::Brightness(s.monitor));
    }
    a.cut_top(12.0);
    tiles_or_mixer(ui, a.cut_top(mid_block_height(st)));
    a.cut_top(10.0);
}

fn main_poster(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let yellow = rgb(0xfacc15);
    let second = if c.dark { rgb(0xf4f4f7) } else { rgb(0x18181e) };
    let poster_block = |ui: &mut Ui, r: Rect, v: f32, bg: Color, title: &str, glyph: char, slide: Slide| {
        let v = v.clamp(0.0, 1.0);
        let mut left = r;
        let right = left.cut_right(94.0);
        let block_ink = ink_on(bg);
        ui.p.fill(r, 15.0, c.card);
        let fill_w = (left.h + (left.w - left.h) * v).clamp(left.h, left.w);
        ui.p.fill(rect(left.x, left.y, fill_w, left.h), 15.0, bg);
        ui.text(title, rect(left.x + 12.0, left.y + 6.0, left.w - 16.0, 15.0), 11.0, 600, block_ink);
        ui.text(&format!("{}", (v * 100.0).round() as u32), rect(left.x + 12.0, left.y + 20.0, left.w - 16.0, 32.0), 27.0, 700, block_ink);
        ui.p.icon(glyph, rect(right.x, right.y + 8.0, right.w, 22.0), 16.0, c.text);
        ui.center(title, rect(right.x, right.bottom() - 22.0, right.w, 16.0), 11.0, 500, c.dim);
        let s = ui.spot(left, title, 15.0, Act::Slide(slide));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    };
    let vol = if st.sound.muted { 0.0 } else { st.sound.volume };
    poster_block(ui, a.cut_top(58.0), vol, yellow, tr("Volume"), volume_glyph(st), Slide::Volume);
    a.cut_top(6.0);
    if let Some(s) = brightness(st, ui.ctx) {
        poster_block(ui, a.cut_top(58.0), s.level, second, tr("Brightness"), g::SUN, Slide::Brightness(s.monitor));
        a.cut_top(6.0);
    }
    a.cut_top(2.0);
    let (wg, wt, ws, won, wa, wm) = wifi_info(st);
    conn_row(ui, a.cut_top(52.0), wg, wt, &ws, won, yellow, wa, wm);
    a.cut_top(6.0);
    let (bg, bt, bs, bon, ba, bm) = bt_info(st);
    conn_row(ui, a.cut_top(52.0), bg, bt, &bs, bon, yellow, ba, bm);
    a.cut_top(10.0);
    tiles_or_mixer(ui, a.cut_top(mid_block_height(st)));
    a.cut_top(10.0);
}

fn tiles_or_mixer(ui: &mut Ui, mut tiles: Rect) {
    let (st, c) = (ui.st, ui.c);
    if st.mixer {
        ui.text(tr("Volume mixer"), tiles.cut_top(28.0).inset(4.0, 0.0), 13.0, 700, c.dim);
        ui.out.body = Some((tiles, session_height(st)));
        return;
    }
    // Keep pagination dots (`— •`) 100% static in Chrome while hosting ONLY the 4×3 tile grid
    // inside `ui.out.body` so horizontal swiping transitions ONLY the tiles with ZERO panel flicker!
    if st.cfg.look.panel_look == PanelLook::Smooth && tiles.h >= 170.0 {
        let dots_bar = tiles.cut_bottom(16.0);
        tiles.cut_bottom(4.0);
        let page = st.quick_page.min(1);
        let total_w = 18.0 + 7.0 + 6.0;
        let mut dx = dots_bar.cx() - total_w / 2.0;
        for p in 0..2u8 {
            let active = page == p;
            let dw = if active { 18.0 } else { 6.0 };
            let dr = rect(dx, dots_bar.cy() - 2.5, dw, 5.0);
            ui.p.fill(dr, 2.5, if active { c.text } else { c.track });
            let hit = rect(dx - 5.0, dots_bar.y, dw + 10.0, dots_bar.h);
            ui.spot(hit, if p == 0 { tr("Earlier") } else { tr("Later") }, 6.0, Act::QuickPage(p)).role = Role::Radio(active);
            dx += dw + 7.0;
        }
    }
    ui.out.body = Some((tiles, tiles.h));
}

fn tray_and_footer(ui: &mut Ui, mut a: Rect) {
    let c = ui.c;
    // Clean Smooth stadium footer: Look | All settings.
    let foot = a.cut_top(38.0);
    let cols = foot.columns(2, 10.0);
    let foot_r = match c.pack {
        lumo_core::color::Pack::Graphite | lumo_core::color::Pack::Ink => c.control_radius,
        _ => 19.0,
    };
    ui.p.fill(cols[0], foot_r, c.card);
    ui.center(tr("Look"), cols[0], 13.5, 700, c.text);
    ui.spot(cols[0], tr("Look"), foot_r, Act::Open(What::Quick(Quick::Look)));

    ui.p.fill(cols[1], foot_r, c.card);
    ui.center(tr("All settings"), cols[1], 13.5, 700, c.text);
    ui.spot(cols[1], tr("All settings"), foot_r, Act::Open(What::Settings(Page::General)));
}

/// Human-friendly label for each configurable Theme Studio target part.
pub fn part_label(p: ThemePart) -> &'static str {
    match p {
        ThemePart::Everywhere => "All",
        ThemePart::Bar => "Bar",
        ThemePart::Start => "Start",
        ThemePart::Quick => "Quick",
        ThemePart::Home => "Home",
        ThemePart::Notifications => "Alerts",
        ThemePart::Settings => "Settings",
    }
}

/// Draw the curated 3×3 Flagship Theme Cards grid (all 9 themes starting with `Monochrome`:
/// `Monochrome`, `Pure black`, `Ocean`, `Sunset`, `Silk`, `Aurora`, `Forest`, `Pebbles`, `Ember`)
/// with miniature live surface+toggle+accent previews and plain-English subtitles so every theme
/// is unmistakably clear at a glance.
pub fn draw_theme_cards(ui: &mut Ui, a: Rect, target: ThemePart, dark: bool) {
    let (st, c) = (ui.st, ui.c);
    let active = st.cfg.look.theme_for(target);
    let pack = st.cfg.look.panel_look.pack();
    let rows_n = ColorTheme::ALL.len().div_ceil(3);
    let gap = if a.h >= 240.0 { 10.0 } else { 7.0 };
    let row_h = ((a.h - gap * (rows_n.saturating_sub(1) as f32)) / rows_n as f32).max(46.0);
    let show_sub = row_h >= 72.0;
    let mut area = a;
    for (ri, row) in ColorTheme::ALL.chunks(3).enumerate() {
        for (&theme, cell) in row.iter().zip(area.cut_top(row_h).columns(3, gap)) {
            let on = theme == active;
            let preview = Palette::for_theme(dark, theme, 0.9, pack, false);
            let (g_top, g_bot) = theme.card_gradient(dark);
            let rad = (c.card_radius - 1.0).clamp(11.0, 15.0);
            ui.p.fill_gradient(cell, rad, &[(0.0, g_top), (1.0, g_bot)], false);
            ui.p.stroke(cell, rad, if on { 2.0 } else { 1.0 }, if on { c.accent } else { c.line });

            let footer_h = if show_sub { 36.0 } else { 20.0 };
            let mini_h = (cell.h - footer_h - 10.0).clamp(18.0, 44.0);
            let top = rect(cell.x + 9.0, cell.y + 8.0, cell.w - 18.0, mini_h);
            ui.p.fill(top, 8.0, preview.card);
            let mid_y = top.y + (mini_h * 0.34).max(6.0);
            // Mini elevated panel row: contrasting label bar left + active toggle pill right.
            let pill_w = 18.0_f32.min(top.w * 0.28);
            let pill_h = 9.0_f32.min(mini_h * 0.36).max(6.0);
            let pill = rect(top.right() - pill_w - 6.0, mid_y - pill_h * 0.5, pill_w, pill_h);
            ui.p.fill(pill, pill_h * 0.5, preview.accent);
            ui.p.circle(pill.right() - pill_h * 0.5, pill.cy(), (pill_h * 0.36).max(2.0), preview.on_accent);

            ui.p.circle(top.x + 8.0, mid_y, 3.2, preview.accent);
            let title_w = (pill.x - (top.x + 16.0) - 6.0).max(12.0);
            ui.p.fill(rect(top.x + 16.0, mid_y - 2.2, title_w, 4.4), 2.2, preview.text.alpha(0.36));

            if mini_h >= 24.0 {
                let track_y = top.bottom() - 8.5;
                ui.p.fill(rect(top.x + 6.0, track_y, (top.w - 12.0).max(12.0), 4.0), 2.0, preview.track);
                ui.p.fill(rect(top.x + 6.0, track_y, ((top.w - 12.0) * 0.64).max(8.0), 4.0), 2.0, preview.accent);
            }

            let label_col = if dark { Color::WHITE.alpha(if on { 0.98 } else { 0.90 }) } else { preview.text };
            if show_sub {
                ui.center(
                    tr(theme.name()),
                    rect(cell.x + 4.0, cell.bottom() - 35.0, cell.w - 8.0, 17.0),
                    12.0,
                    700,
                    label_col,
                );
                ui.center(
                    tr(theme.subtitle()),
                    rect(cell.x + 4.0, cell.bottom() - 18.0, cell.w - 8.0, 14.0),
                    10.2,
                    500,
                    label_col.alpha(0.68),
                );
            } else {
                ui.center(
                    tr(theme.name()),
                    rect(cell.x + 4.0, cell.bottom() - 19.0, cell.w - 8.0, 16.0),
                    10.8,
                    if on { 700 } else { 600 },
                    label_col,
                );
            }
            let act = if target == ThemePart::Everywhere {
                Act::SetThemeGlobal(theme)
            } else {
                Act::SetTheme(target, theme)
            };
            ui.spot(cell, tr(theme.name()), rad, act).role = Role::Radio(on);
        }
        if ri + 1 < rows_n {
            area.cut_top(gap);
        }
    }
}

/// Interactive Theme Studio + App-Wide Design Pack Switcher.
fn look_picker(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    head(ui, &mut a, tr("Look & Themes"), None);
    let cur = st.cfg.look.panel_look;
    let all = PanelLook::ALL;
    let idx = all.iter().position(|x| *x == cur).unwrap_or(0);
    let prev_look = all[(idx + all.len() - 1) % all.len()];
    let next_look = all[(idx + 1) % all.len()];

    // Compact Pack carousel preview stage with peeking neighbour packs & directional < > arrows.
    let stage = a.cut_top(196.0);
    ui.card(stage);
    ui.p.clip(stage);
    let peek_l = rect(stage.x - 52.0, stage.y + 18.0, 104.0, 112.0);
    let peek_r = rect(stage.right() - 52.0, stage.y + 18.0, 104.0, 112.0);
    draw_mini_look(ui, peek_l, prev_look, 0.38);
    draw_mini_look(ui, peek_r, next_look, 0.38);

    let preview = rect(stage.cx() - 72.0, stage.y + 10.0, 144.0, 126.0);
    draw_mini_look(ui, preview, cur, 1.0);
    ui.p.unclip();

    let prev_btn = rect(stage.x + 12.0, stage.y + 56.0, 32.0, 32.0);
    let next_btn = rect(stage.right() - 44.0, stage.y + 56.0, 32.0, 32.0);
    ui.p.circle(prev_btn.cx(), prev_btn.cy(), 16.0, c.raised);
    ui.p.icon(g::LEFT, prev_btn, 12.5, c.text);
    ui.spot(prev_btn, tr("Earlier"), 16.0, Act::LookStep(-1));

    ui.p.circle(next_btn.cx(), next_btn.cy(), 16.0, c.raised);
    ui.p.icon(g::RIGHT, next_btn, 12.5, c.text);
    ui.spot(next_btn, tr("Later"), 16.0, Act::LookStep(1));

    let (name, sub) = look_meta(cur);
    ui.center(name, rect(stage.x, preview.bottom() + 4.0, stage.w, 20.0), 15.0, 700, c.text);
    ui.center(sub, rect(stage.x, preview.bottom() + 24.0, stage.w, 15.0), 11.2, 500, c.dim);

    let dots_y = stage.bottom() - 10.0;
    let total_w = (all.len() - 1) as f32 * 11.0 + 20.0;
    let mut dx = stage.cx() - total_w / 2.0;
    for (i, _) in all.iter().enumerate() {
        let on = i == idx;
        let w = if on { 16.0 } else { 5.0 };
        ui.p.fill(rect(dx, dots_y - 2.5, w, 5.0), 2.5, if on { c.accent } else { c.track });
        dx += w + 6.0;
    }

    a.cut_top(10.0);
    // Direct 3×2 Pack quick-pick chips.
    for row in all.chunks(3) {
        let r = a.cut_top(32.0);
        for (look, cell) in row.iter().zip(r.columns(3, 6.0)) {
            let on = *look == cur;
            let rad = c.control_radius;
            ui.p.fill(cell, rad, if on { c.accent } else { c.card });
            ui.center(look_meta(*look).0, cell, 12.0, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
            let l = *look;
            ui.spot(cell, look_meta(l).0, rad, Act::Set(Rc::new(move |cfg| cfg.look.panel_look = l))).role = Role::Radio(on);
        }
        a.cut_top(6.0);
    }

    a.cut_top(4.0);
    // Theme Studio: Scope selector (Everywhere OR specific part) + 8 curated Theme Cards!
    let target = st.theme_target;
    let mut th_head = a.cut_top(22.0);
    if target != ThemePart::Everywhere && st.cfg.look.part_themes.contains_key(&target) {
        let rl = tr("Reset");
        let rw = ui.p.measure(rl, 11.5, 700) + 16.0;
        let rb = th_head.cut_right(rw);
        ui.p.fill(rb, 10.0, c.track);
        ui.center(rl, rb, 11.0, 700, c.text);
        ui.spot(rb, rl, 10.0, Act::ResetPartTheme(target));
    }
    ui.text(tr("Apply theme to"), th_head, 12.0, 700, c.dim);
    a.cut_top(5.0);

    // Proportional wrapping scope pills balanced cleanly across rows so every localized label
    // fits comfortably without awkward 6+1 orphan chips or clipping across all 16 languages.
    const CHIP_H: f32 = 26.0;
    const CHIP_GAP_X: f32 = 6.0;
    const CHIP_GAP_Y: f32 = 6.0;
    const CHIP_TEXT: f32 = 11.0;
    const CHIP_PAD_X: f32 = 22.0;

    let items: Vec<(ThemePart, &'static str, f32)> = ThemePart::ALL
        .iter()
        .map(|&part| {
            let pl = tr(part_label(part));
            let chip_w = (ui.p.measure(pl, CHIP_TEXT, 700) + CHIP_PAD_X).clamp(44.0, a.w);
            (part, pl, chip_w)
        })
        .collect();

    let row_width = |slice: &[(ThemePart, &'static str, f32)]| -> f32 {
        slice.iter().map(|(_, _, w)| *w).sum::<f32>() + CHIP_GAP_X * slice.len().saturating_sub(1) as f32
    };

    // Prefer 1 row if all 7 fit naturally, else balanced 2-row split (`4 + 3` or best valid split),
    // falling back to greedy wrapping only if a locale ever needed 3 rows.
    let rows: Vec<Vec<(ThemePart, &'static str, f32)>> = if row_width(&items) <= a.w {
        vec![items]
    } else if let Some(split) = (1..items.len())
        .filter(|&k| row_width(&items[..k]) <= a.w && row_width(&items[k..]) <= a.w)
        .min_by(|&a_k, &b_k| {
            let da = (row_width(&items[..a_k]) - row_width(&items[a_k..])).abs();
            let db = (row_width(&items[..b_k]) - row_width(&items[b_k..])).abs();
            da.total_cmp(&db)
        })
    {
        vec![items[..split].to_vec(), items[split..].to_vec()]
    } else {
        let mut wrapped = Vec::new();
        let mut cur_row: Vec<(ThemePart, &'static str, f32)> = Vec::new();
        let mut cur_w = 0.0_f32;
        for item in items {
            let next_w = if cur_row.is_empty() { item.2 } else { cur_w + CHIP_GAP_X + item.2 };
            if !cur_row.is_empty() && next_w > a.w {
                wrapped.push(std::mem::take(&mut cur_row));
                cur_w = item.2;
            } else {
                cur_w = next_w;
            }
            cur_row.push(item);
        }
        if !cur_row.is_empty() {
            wrapped.push(cur_row);
        }
        wrapped
    };

    let chip_rad = (CHIP_H * 0.5).min(c.control_radius.max(11.0));
    for (ri, row) in rows.iter().enumerate() {
        let line = a.cut_top(CHIP_H);
        let total_w = row_width(row);
        let mut x = line.x;
        let scale = if total_w > line.w && total_w > 0.0 { line.w / total_w } else { 1.0 };
        for &(part, pl, raw_w) in row {
            let w = (raw_w * scale).floor();
            let cell = rect(x, line.y, w, CHIP_H);
            let on = part == target;
            let has_override = part != ThemePart::Everywhere && st.cfg.look.part_themes.contains_key(&part);
            ui.p.fill(cell, chip_rad, if on { c.accent } else { c.card });
            ui.center(pl, cell.inset(3.0, 0.0), CHIP_TEXT, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
            if has_override && !on {
                ui.p.circle(cell.right() - 5.5, cell.y + 5.5, 2.2, st.cfg.look.theme_for(part).accent(c.dark));
            }
            ui.spot(cell, pl, chip_rad, Act::ThemeTarget(part)).role = Role::Radio(on);
            x += w + CHIP_GAP_X;
        }
        if ri + 1 < rows.len() {
            a.cut_top(CHIP_GAP_Y);
        }
    }
    a.cut_top(9.0);

    let cards_h = a.h.clamp(158.0, 168.0);
    draw_theme_cards(ui, a.cut_top(cards_h), target, c.dark);
}

/// Crisp vector miniature preview of each of the 6 App-Wide Smooth Packs.
fn draw_mini_look(ui: &Ui, r: Rect, look: PanelLook, alpha: f32) {
    let dark_card = Color::WHITE.alpha(0.11 * alpha);
    let dark_track = Color::WHITE.alpha(0.20 * alpha);
    let dark_dim = Color::WHITE.alpha(0.68 * alpha);
    let dark_faint = Color::WHITE.alpha(0.42 * alpha);
    let emerald = rgb(0x2ed573).alpha(alpha);
    let rad = (look.pack().radii().0 * 0.62).clamp(11.0, 20.0);
    let bg = match look {
        PanelLook::Glow => rgb(0x12101c),
        PanelLook::Graphite => rgb(0x131418),
        PanelLook::Ink => rgb(0x09090b),
        _ => rgb(0x0d0d10),
    }
    .alpha(alpha);
    ui.p.fill(r, rad, bg);
    let mut a = r.inset(10.0, 10.0);
    match look {
        PanelLook::Smooth => {
            ui.p.fill(a.cut_top(22.0), 6.0, dark_card);
            a.cut_top(4.0);
            ui.p.fill(a.cut_top(22.0), 6.0, dark_card);
            a.cut_top(6.0);
            for _ in 0..2 {
                for cell in a.cut_top(20.0).columns(4, 3.0) {
                    ui.p.fill(cell, 5.0, dark_card);
                }
                a.cut_top(4.0);
            }
            for frac in [0.65, 0.72] {
                let mut s = a.cut_top(16.0);
                let num = s.cut_right(22.0);
                s.cut_right(3.0);
                ui.p.fill(num, 4.0, dark_card);
                ui.p.fill(s, 5.0, dark_card);
                ui.p.fill(rect(s.x, s.y, s.w * frac, s.h), 5.0, rgb(0xf4f4f7).alpha(alpha));
                a.cut_top(4.0);
            }
        }
        PanelLook::Pebbles => {
            let top = a.cut_top(40.0).columns(2, 5.0);
            ui.p.fill(top[0], 10.0, rgb(0x38bdf8).alpha(alpha));
            ui.p.fill(top[1], 10.0, rgb(0x8b5cf6).alpha(alpha));
            a.cut_top(6.0);
            let mid = a.cut_top(58.0).columns(2, 5.0);
            let s = mid[0].columns(2, 4.0);
            for (k, col) in s.into_iter().zip([0.62, 0.78]) {
                ui.p.fill(k, 8.0, dark_card);
                let fh = k.h * col;
                ui.p.fill(rect(k.x, k.bottom() - fh, k.w, fh), 8.0, rgb(0xf4f4f7).alpha(alpha));
            }
            for row in [rect(mid[1].x, mid[1].y, mid[1].w, 27.0), rect(mid[1].x, mid[1].y + 31.0, mid[1].w, 27.0)] {
                for dot in row.columns(2, 4.0) {
                    ui.p.circle(dot.cx(), dot.cy(), 11.5, dark_card);
                }
            }
            a.cut_top(6.0);
            let bot = a.cut_top(24.0).columns(4, 4.0);
            ui.p.circle(bot[1].cx(), bot[1].cy(), 11.0, emerald);
            for i in [0, 2, 3] {
                ui.p.circle(bot[i].cx(), bot[i].cy(), 11.0, dark_card);
            }
        }
        PanelLook::Graphite => {
            let lime = rgb(0xc5f842).alpha(alpha);
            let top = a.cut_top(38.0).columns(2, 5.0);
            ui.p.fill(top[0], 7.0, lime);
            ui.p.fill(top[1], 7.0, lime);
            a.cut_top(10.0);
            for fill in [10usize, 12] {
                let bar = a.cut_top(14.0);
                let sw = (bar.w - 15.0 * 2.5) / 16.0;
                for i in 0..16 {
                    ui.p.fill(rect(bar.x + i as f32 * (sw + 2.5), bar.y, sw.max(2.0), bar.h), 1.5, if i < fill { lime } else { dark_track });
                }
                a.cut_top(10.0);
            }
            for cell in a.cut_top(24.0).columns(4, 4.0) {
                ui.p.fill(cell, 5.0, dark_card);
            }
        }
        PanelLook::Ink => {
            ui.text("84%", a.cut_top(30.0), 21.0, 300, Color::WHITE.alpha(alpha));
            a.cut_top(6.0);
            for (l, r_col) in [("Wi-Fi", rgb(0x38bdf8).alpha(alpha)), ("Bluetooth", rgb(0x38bdf8).alpha(alpha)), ("Quiet", dark_faint)] {
                let row = a.cut_top(16.0);
                ui.text(l, row, 9.5, 500, dark_dim);
                ui.p.fill(rect(row.right() - 24.0, row.cy() - 2.0, 24.0, 4.0), 2.0, r_col);
            }
            a.cut_top(10.0);
            for f in [0.65, 0.72] {
                let bar = a.cut_top(14.0);
                ui.p.fill(rect(bar.x, bar.cy() - 1.0, bar.w, 2.0), 1.0, dark_track);
                ui.p.fill(rect(bar.x, bar.cy() - 1.0, bar.w * f, 2.0), 1.0, Color::WHITE.alpha(alpha));
                ui.p.circle(bar.x + bar.w * f, bar.cy(), 3.2, Color::WHITE.alpha(alpha));
            }
        }
        PanelLook::Glow => {
            let violet = rgb(0xa78bfa).alpha(alpha);
            let dials = a.cut_top(62.0).columns(2, 6.0);
            for (d, (val, num)) in dials.into_iter().zip([(0.62, "62"), (0.70, "70")]) {
                ui.p.ring(d.cx(), d.cy(), 22.0, 3.8, val, violet, dark_track);
                ui.center(num, d, 12.5, 700, Color::WHITE.alpha(alpha));
            }
            a.cut_top(8.0);
            ui.p.fill(a.cut_top(22.0), 7.0, dark_card);
            a.cut_top(4.0);
            ui.p.fill(a.cut_top(22.0), 7.0, dark_card);
            a.cut_top(6.0);
            for cell in a.cut_top(14.0).columns(4, 3.0) {
                ui.p.fill(cell, 4.0, dark_card);
            }
        }
        PanelLook::Poster => {
            let yellow = rgb(0xfacc15).alpha(alpha);
            let b1 = a.cut_top(34.0);
            ui.p.fill(b1, 8.0, dark_card);
            ui.p.fill(rect(b1.x, b1.y, b1.w * 0.68, b1.h), 8.0, yellow);
            ui.text("62", rect(b1.x + 8.0, b1.y + 4.0, 40.0, 26.0), 18.0, 700, rgb(0x0b0b0e).alpha(alpha));
            a.cut_top(5.0);
            let b2 = a.cut_top(34.0);
            ui.p.fill(b2, 8.0, dark_card);
            ui.p.fill(rect(b2.x, b2.y, b2.w * 0.72, b2.h), 8.0, rgb(0xf4f4f7).alpha(alpha));
            ui.text("70", rect(b2.x + 8.0, b2.y + 4.0, 40.0, 26.0), 18.0, 700, rgb(0x0b0b0e).alpha(alpha));
            a.cut_top(8.0);
            ui.p.fill(a.cut_top(22.0), 6.0, dark_card);
            a.cut_top(4.0);
            ui.p.fill(a.cut_top(22.0), 6.0, dark_card);
        }
    }
}

fn shortcuts(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let focus = st.timer.as_ref().is_some_and(|t| t.focus);
    let saver_on = st.battery.as_ref().is_some_and(|b| b.saver) || st.mode == Some(Mode::Efficiency);
    let has_bright = brightness(st, ui.ctx).is_some();

    // Isolated 4×3 Quick Settings tile deck on Smooth (pagination dots stay rock-steady in Chrome),
    // compact 2×4 on alternative packs so every pack fits 1366×768 cleanly.
    if st.cfg.look.panel_look == PanelLook::Smooth && a.h >= 150.0 {
        let page = st.quick_page.min(1);
        let grid_tiles: Vec<(char, &str, Option<bool>, Act)> = if page == 0 {
            vec![
                (g::AIRPLANE, tr("Airplane"), None, Act::Url("ms-settings:network-airplanemode".into())),
                (g::LEAF, tr("Saver"), Some(saver_on), Act::ToggleBatterySaver),
                (g::MOON, tr("Night"), Some(st.night_light), Act::ToggleNightLight),
                (g::TILE, tr("Tile"), None, Act::TileWindows),
                (g::HOTSPOT, tr("Hotspot"), None, Act::Url("ms-settings:network-mobilehotspot".into())),
                (g::SHIELD, "VPN", None, Act::Url("ms-settings:network-vpn".into())),
                (g::DISPLAYS, tr("Displays"), None, Act::Url("ms-settings:display".into())),
                (g::CAST, tr("Cast"), None, Act::Url("ms-settings:connecteddevices".into())),
                (g::SNIP, tr("Snip"), None, Act::Url("ms-screenclip:".into())),
                (g::RECORD, tr("Record"), None, Act::Url("ms-settings:gaming-gamedvr".into())),
                (g::BELL_OFF, tr("Quiet"), Some(st.cfg.alerts.do_not_disturb), Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true))),
                (g::ACCESS, tr("Access"), None, Act::Url("ms-settings:easeofaccess".into())),
            ]
        } else {
            vec![
                (g::FOCUS, tr("Focus"), Some(focus), if focus { Act::TimerStop } else { Act::Focus }),
                (g::BRUSH, if c.dark { tr("Dark") } else { tr("Light") }, Some(c.dark), {
                    let dark = c.dark;
                    Act::Set(Rc::new(move |c| c.look.theme = if dark { lumo_core::config::Theme::Light } else { lumo_core::config::Theme::Dark }))
                }),
                (g::PICKER, tr("Colour"), None, Act::ColorPicker),
                (g::PIN, tr("Pin icons"), None, Act::Open(What::Quick(Quick::Tray))),
                (g::SPACES, tr("Spaces"), None, Act::Open(What::Spaces)),
                (g::POWER_BATTERY, tr("Power"), None, Act::Open(What::Quick(Quick::Power))),
                (g::CALC, tr("Calc"), None, Act::Open(What::Calc)),
                (g::VOICE_MIXER, tr("Voice Mixer"), Some(st.cfg.voice.enabled), Act::Open(What::Voice)),
            ]
        };
        let row_h = ((a.h - 12.0) / 3.0).max(50.0);
        let mut it = grid_tiles.into_iter();
        for r_idx in 0..3 {
            for r in a.cut_top(row_h).columns(4, 7.0) {
                if let Some((gl, l, on, act)) = it.next() {
                    small(ui, r, gl, l, on, act);
                }
            }
            if r_idx < 2 {
                a.cut_top(6.0);
            }
        }
        return;
    }

    let eighth = if has_bright {
        (g::SPEAKER, tr("Sound"), None, Act::Open(What::Quick(Quick::Sound)))
    } else {
        (g::POWER_BATTERY, tr("Power"), None, Act::Open(What::Quick(Quick::Power)))
    };
    let tiles: [(char, &str, Option<bool>, Act); 8] = [
        (g::MOON, tr("Quiet"), Some(st.cfg.alerts.do_not_disturb), Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true))),
        (g::FOCUS, tr("Focus"), Some(focus), if focus { Act::TimerStop } else { Act::Focus }),
        (g::BRUSH, if c.dark { tr("Dark") } else { tr("Light") }, Some(c.dark), {
            let dark = c.dark;
            Act::Set(Rc::new(move |c| c.look.theme = if dark { lumo_core::config::Theme::Light } else { lumo_core::config::Theme::Dark }))
        }),
        (g::NIGHT, tr("Night light"), Some(st.night_light), Act::ToggleNightLight),
        (g::SNIP, tr("Screenshot"), None, Act::Url("ms-screenclip:".into())),
        (g::PICKER, tr("Colour picker"), None, Act::ColorPicker),
        (g::PIN, tr("Pin icons"), None, Act::Open(What::Quick(Quick::Tray))),
        eighth,
    ];
    let mut it = tiles.into_iter();
    let row_h = ((a.h - 8.0) / 2.0).max(56.0);
    for r_idx in 0..2 {
        for r in a.cut_top(row_h).columns(4, 7.0) {
            if let Some((gl, l, on, act)) = it.next() {
                small(ui, r, gl, l, on, act);
            }
        }
        if r_idx == 0 {
            a.cut_top(8.0);
        }
    }
}

fn wifi(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let on = st.net.wifi.unwrap_or(false);

    ui.out.entrance = Some(Entrance::card(0));
    // Sleek header matching live_audit/16_wifi_full.png: `<  Wi-Fi` left, `↻` Refresh + toggle right.
    let mut h = a.cut_top(38.0);
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);
    let back = h.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Quick(Quick::Main))).tip = Some(tr("Back").into());
    h.cut_left(10.0);
    if let Some(w_on) = st.net.wifi {
        ui.toggle(h.cut_right(50.0), 0.0, 13.0, w_on, "Wi-Fi", Act::Wifi(!w_on));
        h.cut_right(8.0);
    }
    if on {
        let ref_r = h.cut_right(32.0).center(30.0, 30.0);
        ui.p.icon(g::REFRESH, ref_r, 17.0, if st.net.scanning { c.faint } else { c.text });
        let s = ui.spot(ref_r, tr("Refresh"), 15.0, if st.net.scanning { Act::None } else { Act::RefreshWifi });
        s.tip = Some(tr("Refresh").into());
        h.cut_right(6.0);
    }
    ui.text("Wi-Fi", h, 18.0, 700, c.text);

    // Bottom 4 quick connectivity tiles matching live_audit/16_wifi_full.png (`Hotspot`, `VPN`, `Airplane`, `Settings`).
    let foot = a.cut_bottom(62.0);
    a.cut_bottom(12.0);
    let footer_tiles: [(char, &str, Act); 4] = [
        (g::HOTSPOT, tr("Hotspot"), Act::Url("ms-settings:network-mobilehotspot".into())),
        (g::SHIELD, "VPN", Act::Url("ms-settings:network-vpn".into())),
        (g::AIRPLANE, tr("Airplane"), Act::Url("ms-settings:network-airplanemode".into())),
        (g::SETTINGS, tr("Settings"), Act::Url("ms-settings:network-wifi".into())),
    ];
    for (cell, (gl, lbl, act)) in foot.columns(4, 7.0).into_iter().zip(footer_tiles) {
        small(ui, cell, gl, lbl, None, act);
    }

    if !on {
        ui.empty(a, g::WIFI[0], tr("Wi-Fi is off"), "");
        return;
    }

    // Connected current network hero card with concentric ripple badge + 1-line specs + Disconnect + IPv4.
    let connected_row = st.net.networks.iter().find(|w| w.connected);
    if let Some(details) = &st.net.details {
        draw_wifi_hero(ui, a.cut_top(114.0), details);
        a.cut_top(12.0);
    } else if let Some(w) = connected_row {
        let fallback = lumo_platform::net::WifiDetails {
            ssid: w.ssid.clone(),
            signal_pct: w.signal,
            band: w.band.clone(),
            channel: 0,
            rx_mbps: 0,
            tx_mbps: 0,
            security: if !w.security.is_empty() {
                w.security.clone()
            } else if w.secure {
                "WPA2".into()
            } else {
                "Open".into()
            },
            ipv4: String::new(),
            wifi_gen: String::new(),
        };
        draw_wifi_hero(ui, a.cut_top(114.0), &fallback);
        a.cut_top(12.0);
    }

    let others = wifi_other_networks(st);
    if st.net.blocked && others.is_empty() {
        ui.empty(rect(a.x, a.y, a.w, (a.h - 40.0).max(60.0)), g::PLACE, tr("Windows hides the network list"), tr("Allow location access for desktop apps"));
        if a.h >= 120.0 {
            ui.button(rect(a.cx() - 90.0, a.bottom() - 36.0, 180.0, 34.0), None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-location".into()));
        }
    } else if others.is_empty() && st.net.details.is_none() && connected_row.is_none() {
        ui.empty(a, g::WIFI[4], tr("Looking for networks…"), "");
    } else if others.is_empty() {
        ui.center(
            if st.net.scanning { tr("Looking for networks…") } else { tr("No other networks nearby") },
            a,
            12.5,
            500,
            c.faint,
        );
    } else {
        let ask = st.wifi_ask.is_some() as u8 as f32 * 48.0;
        ui.out.body = Some((a, others.len() as f32 * 48.0 + 12.0 + ask));
    }
}

fn draw_wifi_hero(ui: &mut Ui, card: Rect, d: &lumo_platform::net::WifiDetails) {
    let c = ui.c;
    let rad = (c.card_radius + 2.0).min(20.0);
    ui.tinted_card(card, rad, Some(c.accent));
    ui.p.stroke(card, rad, 1.0, c.accent.alpha(0.28));

    let mut inner = card.inset(14.0, 12.0);
    let badge_slot = inner.cut_left(62.0);
    let bars = (d.signal_pct as usize / 25).clamp(1, 4);
    ui.p.wifi_hero_badge((badge_slot.cx(), badge_slot.cy()), 21.0, c.accent, c.on_accent, bars);
    inner.cut_left(12.0);

    let ssid = if d.ssid.is_empty() { tr("Connected") } else { d.ssid.as_str() };
    ui.text(ssid, inner.cut_top(23.0), 16.5, 700, c.text);
    inner.cut_top(2.0);

    // Compact 1-line specs (`650 Mbit/s · 5 GHz · Wi-Fi 6 (802.11ax)`).
    let mut specs: Vec<String> = Vec::new();
    let mbps = d.rx_mbps.max(d.tx_mbps);
    if mbps > 0 {
        specs.push(format!("{mbps} Mbit/s"));
    }
    if !d.band.is_empty() {
        specs.push(d.band.clone());
    }
    if !d.wifi_gen.is_empty() {
        specs.push(d.wifi_gen.clone());
    } else if !d.security.is_empty() {
        specs.push(d.security.clone());
    }
    if specs.is_empty() {
        specs.push(tr("Connected").to_string());
    }
    ui.text(&specs.join(" · "), inner.cut_top(19.0), 12.2, 500, c.dim);
    inner.cut_top(10.0);

    // Bottom row: inline `Disconnect` pill left + right-aligned IPv4 address.
    let mut bot = inner.cut_top(28.0);
    let disc_lbl = tr("Disconnect");
    let dw = ui.p.measure(disc_lbl, 12.0, 700).ceil() + 26.0;
    let db = bot.cut_left(dw).center(dw, 28.0);
    ui.p.fill(db, 14.0, c.track);
    ui.center(disc_lbl, db, 12.0, 700, c.text);
    ui.spot(db, disc_lbl, 14.0, Act::Disconnect);
    if !d.ipv4.is_empty() {
        bot.cut_left(8.0);
        ui.right(&d.ipv4, bot, 12.0, 500, c.dim);
    }
}

fn bluetooth_device_glyph(name: &str) -> char {
    let low = name.to_ascii_lowercase();
    if low.contains("head") || low.contains("pods") || low.contains("buds") || low.contains("wh-") || low.contains("wf-") || low.contains("qc") || low.contains("ear") {
        g::HEADPHONES
    } else if low.contains("keyb") || low.contains("mx keys") || low.contains("keychron") {
        g::KEYBOARD
    } else if low.contains("mouse") || low.contains("mx master") || low.contains("g pro") || low.contains("viper") || low.contains("trackpad") {
        g::MOUSE
    } else if low.contains("xbox") || low.contains("dualsense") || low.contains("controller") || low.contains("gamepad") || low.contains("pro controller") {
        g::GAME
    } else if low.contains("phone") || low.contains("iphone") || low.contains("galaxy") || low.contains("pixel") {
        g::MOBILE
    } else if low.contains("speaker") || low.contains("jbl") || low.contains("bose") || low.contains("sonos") {
        g::SPEAKER
    } else {
        g::BLUETOOTH
    }
}

fn bluetooth(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.bluetooth.unwrap_or(false);
    head(ui, &mut a, "Bluetooth", st.net.bluetooth.map(|on| (on, Act::Bluetooth(!on))));
    let foot = a.cut_bottom(36.0);
    ui.button(foot, Some(g::ADD), tr("Devices"), Kind::Normal, Act::Url("ms-settings:bluetooth".into()));
    a.cut_bottom(10.0);
    if !on {
        ui.empty(a, g::BLUETOOTH, tr("Bluetooth is off"), "");
    } else if st.net.devices.is_empty() {
        ui.empty(a, g::BLUETOOTH, tr("No paired devices"), "");
    } else {
        let conn = st.net.devices.iter().filter(|d| d.connected).count();
        let heads = (conn > 0) as u8 + (conn < st.net.devices.len()) as u8;
        ui.out.body = Some((a, st.net.devices.len() as f32 * 56.0 + heads as f32 * 24.0 + 4.0));
    }
}

fn power(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    head(ui, &mut a, tr("Power"), None);

    // Hero battery card: bold 60% + On battery/Charging + big vibrant green horizontal battery capsule.
    let hero = a.cut_top(96.0);
    a.cut_top(12.0);
    ui.card(hero);
    let mut hr = hero.inset(18.0, 14.0);
    let (pct_val, pct_txt, status_txt, charging) = match &st.battery {
        Some(b) => {
            let sub = if b.charging {
                tr("Charging").to_string()
            } else if b.plugged {
                tr("Plugged in").to_string()
            } else {
                b.minutes
                    .map_or(tr("On battery").to_string(), |m| format!("{} · {}", tr("On battery"), tr("{} left").replace("{}", &lumo_core::i18n::span(m as i64 * 60))))
            };
            (b.percent as f32 / 100.0, lumo_core::i18n::percent(b.percent), sub, b.charging)
        }
        None => (1.0, "100%".into(), tr("Plugged in").to_string(), false),
    };
    // Big rounded battery capsule on the right.
    let cap_slot = hr.cut_right(98.0);
    let body = rect(cap_slot.x, cap_slot.cy() - 21.0, 90.0, 42.0);
    let nub = rect(body.right() + 3.0, body.cy() - 7.5, 4.5, 15.0);
    let fill_col = if !charging && pct_val <= 0.12 {
        c.bad
    } else if !charging && pct_val <= 0.22 {
        c.warn
    } else {
        rgb(0x2ce66b)
    };
    ui.p.fill(body, 13.0, c.well);
    let inner = body.inset(4.0, 4.0);
    let fill_w = (inner.w * pct_val.clamp(0.0, 1.0)).max(if pct_val > 0.0 { 12.0 } else { 0.0 });
    if fill_w > 0.0 {
        ui.p.fill(rect(inner.x, inner.y, fill_w, inner.h), 9.0, fill_col);
    }
    ui.p.stroke(body, 13.0, 1.6, c.text.alpha(0.28));
    ui.p.fill(nub, 2.2, c.text.alpha(0.32));
    if charging {
        ui.p.icon(g::BOLT, body, 19.0, ink_on(fill_col));
    }

    ui.text(&pct_txt, rect(hr.x, hr.y + 4.0, hr.w, 40.0), 34.0, 800, c.text);
    ui.text(&status_txt, rect(hr.x, hr.y + 46.0, hr.w, 19.0), 13.0, 500, c.dim);

    // Full-width thick white-fill Brightness capsule slider (when monitor supports brightness).
    if let Some(s) = brightness(st, ui.ctx) {
        let num = format!("{}", (s.level.clamp(0.0, 1.0) * 100.0).round() as u32);
        ui.capsule_slider(a.cut_top(48.0), s.level, g::SUN, &num, tr("Brightness"), Slide::Brightness(s.monitor));
        a.cut_top(12.0);
    }

    // Grouped toggles card: Battery saver + Night light.
    let tog = a.cut_top(120.0);
    a.cut_top(12.0);
    ui.card(tog);
    let saver_on = st.battery.as_ref().is_some_and(|b| b.saver) || st.mode == Some(Mode::Efficiency);
    let tr1 = rect(tog.x, tog.y, tog.w, 59.5);
    let tr2 = rect(tog.x, tog.y + 60.5, tog.w, 59.5);
    ui.p.fill(rect(tog.x + 16.0, tog.y + 60.0, tog.w - 32.0, 1.0), 0.0, c.line);
    for (row, gl, title, sub, on, act) in [
        (tr1, g::LEAF, tr("Battery saver"), tr("Less work in the background"), saver_on, Act::ToggleBatterySaver),
        (tr2, g::MOON, tr("Night light"), tr("Warmer colors"), st.night_light, Act::ToggleNightLight),
    ] {
        ui.toggle(row, 14.0, c.card_radius, on, title, act);
        let mut r = row.inset(16.0, 0.0);
        ui.p.icon(gl, r.cut_left(24.0), 20.0, c.text);
        r.cut_left(12.0);
        r.cut_right(62.0);
        ui.text(title, rect(r.x, r.y + 10.0, r.w, 20.0), 14.5, 700, c.text);
        ui.text(sub, rect(r.x, r.y + 31.0, r.w, 18.0), 12.2, 500, c.dim);
    }

    // Grouped actions card: Lock > | Sleep > | Power settings >.
    let act_card = a.cut_top(158.0);
    ui.card(act_card);
    let mut list = act_card;
    let items: [(char, &str, Act); 3] = [
        (g::LOCK, tr("Lock"), Act::Session(Session::Lock)),
        (g::POWER, tr("Sleep"), Act::Session(Session::Sleep)),
        (g::SETTINGS, tr("Power settings"), Act::OpenPowerSettings),
    ];
    for (idx, (gl, label, act)) in items.into_iter().enumerate() {
        let row = list.cut_top(52.5);
        ui.spot(row, label, c.card_radius, act);
        let mut r = row.inset(16.0, 0.0);
        ui.p.icon(gl, r.cut_left(24.0), 20.0, c.text);
        r.cut_left(12.0);
        ui.p.icon(g::RIGHT, r.cut_right(16.0), 15.0, c.dim);
        ui.text(label, r, 14.5, 700, c.text);
        if idx < 2 {
            ui.p.fill(rect(row.x + 16.0, row.bottom() - 0.5, row.w - 32.0, 1.0), 0.0, c.line);
        }
    }
}

fn choice(ui: &mut Ui, r: Rect, label: &str, on: bool, act: Act) {
    let c = ui.c;
    ui.p.fill(r, 12.0, if on { c.accent.alpha(0.22) } else { c.card });
    let mut a = r.inset(14.0, 0.0);
    if on {
        ui.p.icon(g::CHECK, a.cut_right(20.0), 13.0, c.accent);
    }
    ui.text(label, a, 13.0, if on { 600 } else { 400 }, c.text);
    ui.spot(r, label, 12.0, act).role = Role::Radio(on);
}

pub fn body(ui: &mut Ui, q: Quick) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    match q {
        Quick::Tray => {
            for i in tray(st) {
                let r = a.cut_top(46.0).inset(0.0, 2.0);
                let key = st.tray[i].pin_key.clone();
                let label = tray_label(st, i);
                let on = st.cfg.bar.tray_pins.contains(&key);
                ui.p.fill(r, 13.0, c.card);
                ui.toggle(r, 12.0, 13.0, on, &label, toggle_pin(key));
                let mut row = r.inset(12.0, 0.0);
                ui.picture(&IconRef::File(format!("tray:{i}")), row.cut_left(22.0).center(16.0, 16.0));
                row.cut_left(10.0);
                row.cut_right(54.0);
                ui.text(&label, row, 13.0, 500, c.text);
            }
        }
        Quick::Wifi => {
            // Single clean grouped rounded card containing all nearby networks with hairline dividers
            // (matching live_audit/16_wifi_full.png).
            let others = wifi_other_networks(st);
            if others.is_empty() {
                return;
            }
            let ask_extra = st.wifi_ask.as_ref().map_or(0.0, |_| 48.0);
            let card_h = others.len() as f32 * 48.0 + 8.0 + ask_extra;
            let group_card = a.cut_top(card_h);
            ui.card(group_card);
            let mut list = group_card.inset(0.0, 4.0);
            let total_n = others.len();
            for (idx, w) in others.into_iter().enumerate() {
                let row = list.cut_top(48.0);
                let ask = w.secure && !w.known;
                ui.spot(row, &w.ssid, 10.0, if w.connected { Act::Disconnect } else { Act::Connect(w.ssid.clone(), ask) }).role = Role::Radio(w.connected);
                let mut r = row.inset(14.0, 0.0);
                ui.p.icon(g::WIFI[(w.signal as usize / 25).clamp(1, 4)], r.cut_left(24.0), 17.5, if w.connected { c.accent } else { c.text });
                r.cut_left(12.0);
                if w.connected {
                    let ck = r.cut_right(24.0).center(22.0, 22.0);
                    ui.p.circle(ck.cx(), ck.cy(), 11.0, c.accent);
                    ui.p.icon(g::CHECK, ck, 13.0, c.on_accent);
                } else {
                    if w.secure {
                        ui.p.icon(g::LOCK, r.cut_right(20.0), 14.5, c.faint);
                    }
                    if w.known {
                        let saved = tr("Saved");
                        let sw = ui.p.measure(saved, 12.0, 500).ceil() + 8.0;
                        ui.right(saved, r.cut_right(sw), 12.0, 500, c.dim);
                    }
                }
                if st.net.failed.as_deref() == Some(&w.ssid) {
                    ui.text(&w.ssid, rect(r.x, r.cy() - 16.0, r.w, 18.0), 14.0, 700, c.text);
                    ui.text(tr("Could not connect"), rect(r.x, r.cy() + 2.0, r.w, 15.0), 11.5, 600, c.warn);
                } else {
                    ui.text(&w.ssid, r, 14.0, 600, c.text);
                }
                if st.wifi_ask.as_deref() == Some(&w.ssid) {
                    let mut f = list.cut_top(48.0).inset(12.0, 5.0);
                    ui.button(f.cut_right(94.0), None, tr("Connect"), Kind::Primary, Act::Submit(Field::WifiPassword));
                    f.cut_right(8.0);
                    ui.field(f, Field::WifiPassword, tr("Password"), Some(g::KEY), 13.0);
                }
                if idx + 1 < total_n {
                    ui.p.fill(rect(row.x + 14.0, row.bottom() - 0.5, row.w - 28.0, 1.0), 0.0, c.line);
                }
            }
        }
        Quick::Bluetooth => {
            let draw_dev = |ui: &mut Ui, a: &mut Rect, d: &lumo_platform::net::Bluetooth| {
                let card = a.cut_top(56.0).inset(0.0, 3.0);
                let q = c.card_radius;
                ui.p.fill(card, q, if d.connected { c.accent.alpha(0.16) } else { c.card });
                if d.connected {
                    ui.p.stroke(card, q, 1.0, c.accent.alpha(0.35));
                }
                ui.spot(card, &d.name, q, Act::Url("ms-settings:bluetooth".into())).role = Role::Radio(d.connected);
                let mut r = card.inset(11.0, 0.0);
                let ic = r.cut_left(34.0).center(34.0, 34.0);
                ui.p.circle(ic.cx(), ic.cy(), 17.0, if d.connected { c.accent } else { c.track });
                ui.p.icon(bluetooth_device_glyph(&d.name), ic, 16.0, if d.connected { c.on_accent } else { c.text });
                r.cut_left(12.0);
                ui.p.icon(g::RIGHT, r.cut_right(16.0), 12.0, c.faint);
                if let Some(b) = d.battery {
                    let pill = r.cut_right(46.0).center(42.0, 22.0);
                    ui.p.fill(pill, 11.0, c.track);
                    ui.center(&lumo_core::i18n::percent(b), pill, 11.5, 700, c.text);
                    r.cut_right(6.0);
                }
                ui.text(&d.name, rect(r.x, r.cy() - 17.0, r.w, 18.0), 13.5, 700, c.text);
                ui.text(
                    if d.connected { tr("Connected") } else { tr("Paired") },
                    rect(r.x, r.cy() + 1.0, r.w, 16.0),
                    11.5,
                    600,
                    if d.connected { c.accent } else { c.dim },
                );
            };
            let connected: Vec<_> = st.net.devices.iter().filter(|d| d.connected).collect();
            let paired: Vec<_> = st.net.devices.iter().filter(|d| !d.connected).collect();
            if !connected.is_empty() {
                ui.text(tr("Connected"), a.cut_top(24.0).inset(4.0, 0.0), 11.5, 700, c.faint);
                for d in connected {
                    draw_dev(ui, &mut a, d);
                }
            }
            if !paired.is_empty() {
                ui.text(tr("Paired"), a.cut_top(24.0).inset(4.0, 0.0), 11.5, 700, c.faint);
                for d in paired {
                    draw_dev(ui, &mut a, d);
                }
            }
        }
        Quick::Sound => {
            ui.text(tr("Play through"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
            for d in &st.sound.devices {
                let r = a.cut_top(44.0).inset(0.0, 2.0);
                choice(ui, r, &d.name, d.id == st.sound.device, Act::Output(d.id.clone()));
            }
            a.cut_top(12.0);
            ui.text(tr("Apps"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
            a.cut_top(4.0);
            sessions(ui, a);
        }
        Quick::Main if st.mixer => sessions(ui, a),
        Quick::Main => shortcuts(ui, a),
        _ => {}
    }
}

fn session_height(st: &State) -> f32 {
    st.sound.sessions.len().max(1) as f32 * 56.0
}

fn sessions(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    if st.sound.sessions.is_empty() {
        ui.text(tr("Nothing is playing"), a.cut_top(40.0).inset(4.0, 0.0), 13.0, 400, c.faint);
    }
    for s in &st.sound.sessions {
        let mut r = a.cut_top(56.0).inset(4.0, 2.0);
        let name = if s.exe.is_empty() { tr("System sounds").to_string() } else { st.app_name(&s.exe) };
        let i = r.cut_left(32.0).center(30.0, 30.0);
        if s.exe.is_empty() {
            ui.p.icon(g::SPEAKER, i, 18.0, c.dim);
        } else {
            ui.picture(&IconRef::App(s.exe.clone()), i);
        }
        ui.spot(i, &format!("{} {name}", if s.muted { tr("Unmute") } else { tr("Mute") }), 9.0, Act::MuteApp(s.exe.clone(), !s.muted)).role = Role::Toggle(s.muted);
        r.cut_left(12.0);
        let mut top = r.cut_top(24.0);
        ui.right(&if s.muted { tr("Muted").to_string() } else { percent(s.volume) }, top.cut_right(64.0), 11.5, 400, c.dim);
        ui.text(&name, top, 12.5, 600, c.text);
        let line = r.cut_top(18.0);
        let v = if s.muted { 0.0 } else { s.volume };
        let b = rect(line.x, line.cy() - 3.0, line.w, 6.0);
        ui.p.fill(b, 3.0, c.track);
        ui.p.fill(rect(b.x, b.y, (b.w * v).max(6.0), 6.0), 3.0, c.accent);
        ui.p.circle(b.x + 6.0 + (b.w - 12.0) * v, b.cy(), 7.0, c.accent.mix(c.text, 0.35));
        let s = ui.spot(line, &name, 0.0, Act::Slide(Slide::App(s.exe.clone())));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_resizes_smoothly_and_fits_in_bounds() {
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        let closed = size(&st, ctx, Quick::Main);
        st.mixer = true;
        let empty_mixer = size(&st, ctx, Quick::Main);
        assert!(empty_mixer.1 < closed.1, "compact mixer when 0-1 audio sessions are playing");
        assert_eq!(session_height(&st), 56.0);
        st.sound.sessions = vec![lumo_platform::audio::Session { exe: String::new(), volume: 0.5, muted: false, playing: true }; 10];
        let full_mixer = size(&st, ctx, Quick::Main);
        assert!(full_mixer.1 > closed.1 && full_mixer.1 <= ctx.h - 24.0);
        assert_eq!(session_height(&st), 560.0);
    }

    #[test]
    fn every_panel_look_fits_with_and_without_mixer() {
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let ctx = Ctx { apps: 10, monitor: 1, w: 1366.0, h: 768.0 };
        for panel_look in PanelLook::ALL {
            let mut st = State::new(Default::default(), look);
            st.cfg.look.panel_look = *panel_look;
            let closed = size(&st, ctx, Quick::Main);
            assert!(closed.0 <= ctx.w && closed.1 <= ctx.h - 24.0, "{panel_look:?}");
            st.mixer = true;
            let opened = size(&st, ctx, Quick::Main);
            assert!(opened.0 <= ctx.w && opened.1 <= ctx.h - 24.0, "{panel_look:?}");
        }
    }

    #[test]
    fn wifi_and_bluetooth_cards_enter_sections_instead_of_toggling() {
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.net.wifi = Some(true);
        st.net.wireless = true;
        st.net.name = "HomeNet".into();
        st.net.bluetooth = Some(true);

        let (_, _, _, _, wifi_act, wifi_alt) = wifi_info(&st);
        assert!(matches!(wifi_act, Act::Open(What::Quick(Quick::Wifi))), "Wi-Fi card must open Quick::Wifi");
        assert!(matches!(wifi_alt, Some(Act::Wifi(false))));

        let (_, _, _, _, bt_act, bt_alt) = bt_info(&st);
        assert!(matches!(bt_act, Act::Open(What::Quick(Quick::Bluetooth))), "Bluetooth card must open Quick::Bluetooth");
        assert!(matches!(bt_alt, Some(Act::Bluetooth(false))));
    }

    #[test]
    fn quick_battery_header_is_not_clickable_and_power_button_sits_by_brightness() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.battery = Some(lumo_platform::power::Battery { percent: 60, plugged: false, charging: false, saver: false, minutes: Some(180) });
        st.screens.push(lumo_platform::power::Screen { monitor: 1, level: 0.55 });
        let ctx = Ctx { apps: 6, monitor: 1, w: 1920.0, h: 1080.0 };
        let (w, h) = size(&st, ctx, Quick::Main);
        let gfx = lumo_compose::Gfx::new().unwrap();
        gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, w, h), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Quick::Main);
                // Top header (y < 52) must have ZERO click spots!
                assert!(!ui.out.spots.iter().any(|s| s.r.y < 52.0), "top battery header must not be clickable");
                let bright = ui.out.spots.iter().find(|s| matches!(s.act, Act::Slide(Slide::Brightness(1)))).expect("brightness slider");
                let pwr = ui
                    .out
                    .spots
                    .iter()
                    .find(|s| matches!(s.act, Act::Open(What::Quick(Quick::Power))) && (s.r.cy() - bright.r.cy()).abs() < 4.0)
                    .expect("Power button right next to Brightness slider");
                assert!(pwr.r.x > bright.r.right(), "Power button sits to the right of Brightness slider");
            })
        })
        .unwrap();
    }
}
