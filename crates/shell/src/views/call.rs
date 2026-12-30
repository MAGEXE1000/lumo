//! Expanded Live Call / Party and Screen Recording control panel.
use crate::state::*;
use crate::ui::*;
use lumo_core::color::{rgb, Color};
use lumo_core::date::countdown;
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use lumo_platform::audio::Device;

const W: f32 = 356.0;
const PAD: f32 = 18.0;
const BARS: usize = 26;
const DEV_ROW: f32 = 54.0;
const HANGUP_RED: Color = rgb(0xe5534b);

fn devices_height(st: &State, recording: bool) -> f32 {
    let inputs = st.sound.input_devices.len().max(1) as f32 * DEV_ROW + 4.0;
    if recording {
        28.0 + inputs + 6.0
    } else {
        let outputs = st.sound.devices.len().max(1) as f32 * DEV_ROW + 4.0;
        28.0 + inputs + 12.0 + 28.0 + outputs + 6.0
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let Some(live) = st.active_live() else {
        return (W, 180.0);
    };
    let rec = live.is_recording() && st.active_call().is_none();
    let switcher_h = if st.live_activities().len() >= 2 { 34.0 + 10.0 } else { 0.0 };
    let top_card = if rec { 184.0 } else { 214.0 };
    let voice_h = if rec { 0.0 } else { 94.0 + 12.0 };
    let devs = devices_height(st, rec);
    let h = PAD + switcher_h + 30.0 + 10.0 + top_card + 12.0 + voice_h + devs + PAD;
    (W, h.min(ctx.h - 28.0))
}

fn active_blue(c: lumo_core::color::Palette) -> Color {
    c.accent
}

fn draw_meter(ui: &Ui, r: Rect, label: &str, level: f32, lit_col: Color) {
    let c = ui.c;
    let mut row = r;
    ui.text(label, row.cut_left(72.0), 13.0, 700, c.dim);
    let level = level.clamp(0.0, 1.0);
    let lit = if level > 0.015 { ((level * BARS as f32).ceil() as usize).clamp(1, BARS) } else { 0 };
    let bar_w = 3.0;
    let gap = ((row.w - BARS as f32 * bar_w) / (BARS.saturating_sub(1) as f32)).max(2.0);
    let bar_h = 13.0;
    let y = row.cy() - bar_h / 2.0;
    let unlit_col = if c.dark { Color::WHITE.alpha(0.18) } else { Color::BLACK.alpha(0.14) };
    for i in 0..BARS {
        let x = row.x + i as f32 * (bar_w + gap);
        if x + bar_w > row.right() + 0.5 {
            break;
        }
        ui.p.fill(rect(x, y, bar_w, bar_h), 1.5, if i < lit { lit_col } else { unlit_col });
    }
}

fn draw_action_tile(ui: &mut Ui, r: Rect, glyph: char, label: &str, colors: (Color, Color), act: Act, toggled: Option<bool>) {
    let (bg, fg) = colors;
    let rad = (ui.c.control_radius + 2.0).clamp(10.0, 15.0);
    ui.p.fill(r, rad, bg);
    ui.p.icon(glyph, rect(r.x, r.y + 8.0, r.w, 26.0), 19.5, fg);
    ui.center(label, rect(r.x + 4.0, r.bottom() - 24.0, r.w - 8.0, 17.0), 11.5, 700, fg);
    let s = ui.spot(r, label, rad, act);
    if let Some(on) = toggled {
        s.role = Role::Toggle(on);
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let Some(live) = st.active_live().cloned() else {
        ui.empty(a, g::PHONE, tr("No active call"), "");
        return;
    };
    let rec = live.is_recording() && st.active_call().is_none();

    ui.out.entrance = Some(Entrance::card(0));
    if super::home::draw_activity_switcher(ui, &mut a) {
        a.cut_top(10.0);
    }

    let head = a.cut_top(30.0);
    ui.enter_heading("call:hdr:title", if rec { tr("Recording") } else { tr("Call") }, head, 19.0, 700, c.text, lumo_compose::Align::Left);
    a.cut_top(10.0);

    let card_h = if rec { 184.0 } else { 214.0 };
    let card = a.cut_top(card_h);
    ui.card(card);
    let mut inner = card.inset(16.0, 14.0);

    // Top identity row: high-res app icon + bold app name + green/red elapsed timer.
    let mut id_row = inner.cut_top(48.0);
    let icon_r = id_row.cut_left(46.0).center(46.0, 46.0);
    let bmp = (!live.activity.icon_key.starts_with("demo:"))
        .then(|| st.icon(&live.activity.icon_key).or_else(|| st.icon(&live.info.key)))
        .flatten();
    if let Some(b) = bmp {
        ui.p.image_fit(&b, icon_r, 1.0);
    } else {
        let badge_col = if rec { HANGUP_RED } else { live.info.color };
        let glyph = match live.info.kind {
            lumo_core::live::CallKind::Party => g::GAME,
            lumo_core::live::CallKind::VideoCall => g::CAMERA,
            lumo_core::live::CallKind::Recording => g::RECORD,
            lumo_core::live::CallKind::VoiceCall => g::PHONE,
            lumo_core::live::CallKind::MicActive => g::MIC,
        };
        ui.p.circle(icon_r.cx(), icon_r.cy(), icon_r.w / 2.0, badge_col);
        ui.p.icon(glyph, icon_r, 22.0, ink_on(badge_col));
    }
    id_row.cut_left(13.0);
    let elapsed = countdown(live.elapsed_secs(std::time::Instant::now()));
    let timer_col = if rec {
        HANGUP_RED
    } else if st.sound.mic_muted {
        c.bad
    } else {
        c.good
    };
    ui.text(&live.info.app, rect(id_row.x, id_row.y + 3.0, id_row.w, 22.0), 15.5, 700, c.text);
    ui.text(&elapsed, rect(id_row.x, id_row.y + 26.0, id_row.w, 18.0), 13.5, 600, timer_col);

    inner.cut_top(14.0);

    // Live audio meters (You + Others for calls; You mic meter for screen recording).
    let you_level = if st.sound.mic_muted { 0.0 } else { st.call_levels.you };
    draw_meter(ui, inner.cut_top(22.0), tr("You"), you_level, c.good);
    if !rec {
        inner.cut_top(6.0);
        let others_level = if st.sound.call_muted { 0.0 } else { st.call_levels.others };
        draw_meter(ui, inner.cut_top(22.0), tr("Others"), others_level, active_blue(c));
    }

    inner.cut_top(14.0);

    // Action buttons row.
    let btn_row = inner.cut_top(58.0);
    let mic_muted = st.sound.mic_muted;
    let call_muted = st.sound.call_muted;
    let tile_bg = if c.dark { rgb(0x28282e) } else { c.track };
    let (mic_bg, mic_fg) = if mic_muted { (HANGUP_RED, Color::WHITE) } else { (tile_bg, c.text) };

    if rec {
        let cols = btn_row.columns(3, 8.0);
        draw_action_tile(ui, cols[0], if mic_muted { g::MIC_OFF } else { g::MIC }, tr("Mic"), (mic_bg, mic_fg), Act::ToggleMicMute, Some(mic_muted));
        draw_action_tile(ui, cols[1], g::EXTERNAL, tr("Open"), (tile_bg, c.text), Act::CallOpenApp, None);
        draw_action_tile(ui, cols[2], g::STOP, tr("Stop"), (HANGUP_RED, Color::WHITE), Act::StopRecording, None);
    } else {
        let cols = btn_row.columns(4, 8.0);
        let (snd_bg, snd_fg) = if call_muted { (HANGUP_RED, Color::WHITE) } else { (tile_bg, c.text) };
        let leave_lbl = if live.info.kind == lumo_core::live::CallKind::Party { tr("Leave") } else { tr("Hang up") };
        draw_action_tile(ui, cols[0], if mic_muted { g::MIC_OFF } else { g::MIC }, tr("Mic"), (mic_bg, mic_fg), Act::ToggleMicMute, Some(mic_muted));
        draw_action_tile(ui, cols[1], if call_muted { g::MUTE } else { g::HEADPHONES }, tr("Sound"), (snd_bg, snd_fg), Act::ToggleCallMute, Some(call_muted));
        draw_action_tile(ui, cols[2], g::EXTERNAL, tr("Open"), (tile_bg, c.text), Act::CallOpenApp, None);
        draw_action_tile(ui, cols[3], g::HANGUP, leave_lbl, (HANGUP_RED, Color::WHITE), Act::CallHangUp, None);
    }

    a.cut_top(12.0);
    if !rec {
        draw_voice_quick_card(ui, a.cut_top(94.0));
        a.cut_top(12.0);
    }
    ui.out.body = Some((a, devices_height(st, rec)));
}

fn draw_voice_quick_card(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let on = st.cfg.voice.enabled;
    ui.card(r);
    let mut inner = r.inset(13.0, 10.0);

    // Top row: Voice Mixer badge + label + power toggle + Open arrow.
    let mut top = inner.cut_top(30.0);
    let open_r = top.cut_right(28.0).center(26.0, 26.0);
    ui.p.circle(open_r.cx(), open_r.cy(), 13.0, c.well);
    ui.p.icon(g::RIGHT, open_r, 12.5, c.text);
    ui.spot(open_r, tr("Voice Mixer"), 13.0, Act::OpenVoice).tip = Some(tr("Voice Mixer").into());
    top.cut_right(6.0);

    let tog_r = top.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(tog_r, on, &c, true);
    ui.spot(tog_r, tr("Voice Mixer"), 11.0, Act::VoiceTogglePower).role = Role::Toggle(on);
    top.cut_right(8.0);

    let icon_r = top.cut_left(26.0).center(26.0, 26.0);
    let bcol = if on { c.good } else { c.accent };
    ui.p.fill(icon_r, 8.0, bcol.alpha(if c.dark { 0.20 } else { 0.14 }));
    ui.p.icon(g::VOICE_MIXER, icon_r, 14.5, bcol);
    top.cut_left(8.0);
    ui.text(tr("Voice Mixer"), top, 13.5, 700, c.text);
    ui.spot(rect(r.x, r.y, tog_r.x - r.x - 4.0, 44.0), tr("Voice Mixer"), 12.0, Act::OpenVoice);

    inner.cut_top(8.0);
    // 1-click quick preset pills right inside the Call panel!
    let prow = inner.cut_top(26.0);
    let mut x = prow.x;
    for preset in st.cfg.voice.presets.iter().take(4) {
        let rem = prow.right() - x;
        if rem < 52.0 {
            break;
        }
        let sel = on && st.cfg.voice.active_preset == preset.id;
        let short = preset.name.split_whitespace().next().unwrap_or(&preset.name);
        let w = (ui.p.measure(short, 11.0, 700).ceil() + 18.0).min(rem).min(96.0);
        let pill = rect(x, prow.y, w, 26.0);
        ui.p.fill(pill, 13.0, if sel { c.accent } else { c.well });
        ui.center(short, pill.inset(4.0, 0.0), 11.0, if sel { 700 } else { 600 }, if sel { c.on_accent } else { c.dim });
        ui.spot(pill, &preset.name, 13.0, Act::VoiceSelectPreset(preset.id.clone())).role = Role::Radio(sel);
        x += w + 5.0;
    }
}

fn draw_device_section(ui: &mut Ui, a: &mut Rect, heading: &str, devices: &[Device], active_id: &str, input: bool) {
    let c = ui.c;
    let blue = active_blue(c);
    ui.text(heading, a.cut_top(24.0).inset(2.0, 0.0), 12.5, 600, c.dim);
    a.cut_top(4.0);
    let card_h = devices.len().max(1) as f32 * DEV_ROW + 4.0;
    let card = a.cut_top(card_h);
    ui.card(card);
    if devices.is_empty() {
        ui.center(if input { tr("No microphones found") } else { tr("No audio outputs found") }, card, 12.5, 400, c.faint);
        return;
    }
    let mut list = card.inset(0.0, 2.0);
    let count = devices.len();
    for (idx, d) in devices.iter().enumerate() {
        let row = list.cut_top(DEV_ROW);
        let on = d.id == active_id;
        let act = if input { Act::InputDevice(d.id.clone()) } else { Act::Output(d.id.clone()) };
        let rad = if count == 1 { c.card_radius } else { 10.0 };
        ui.spot(row.inset(4.0, 2.0), &d.name, rad, act).role = Role::Radio(on);

        let mut inner = row.inset(14.0, 0.0);
        let glyph = if input {
            g::MIC
        } else if d.headphones {
            g::HEADPHONES
        } else {
            g::SPEAKER
        };
        ui.p.icon(glyph, inner.cut_left(24.0), 18.0, if on { blue } else { c.dim });
        inner.cut_left(12.0);

        if on {
            let chk = inner.cut_right(26.0).center(21.0, 21.0);
            ui.p.circle(chk.cx(), chk.cy(), 10.5, blue);
            ui.p.icon(g::CHECK, chk, 11.0, ink_on(blue));
            inner.cut_right(6.0);
        }

        let (primary, secondary) = d.parts();
        if secondary.is_empty() {
            ui.text(primary, inner, 13.5, 700, c.text);
        } else {
            ui.text(primary, rect(inner.x, inner.y + 8.0, inner.w, 20.0), 13.5, 700, c.text);
            ui.text(secondary, rect(inner.x, inner.y + 28.0, inner.w, 17.0), 12.0, 500, c.dim);
        }

        if idx + 1 < count {
            ui.p.fill(rect(row.x + 14.0, row.bottom() - 0.5, row.w - 28.0, 1.0), 0.0, c.line);
        }
    }
}

pub fn body(ui: &mut Ui) {
    let st = ui.st;
    let Some(live) = st.active_live() else { return };
    let rec = live.is_recording() && st.active_call().is_none();
    let mut a = ui.p.area();
    draw_device_section(ui, &mut a, tr("Speak into"), &st.sound.input_devices, &st.sound.input_device, true);
    if !rec {
        a.cut_top(12.0);
        draw_device_section(ui, &mut a, tr("Listen on"), &st.sound.devices, &st.sound.device, false);
    }
}
