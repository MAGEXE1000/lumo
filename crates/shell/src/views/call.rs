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

const VOICE_GREEN: Color = rgb(0x2ed573);

fn body_content_height(st: &State, recording: bool) -> f32 {
    let switcher_h = if st.live_activities().len() >= 2 { 34.0 + 10.0 } else { 0.0 };
    let top_card = if recording { 184.0 } else { 214.0 };
    let head_and_card = switcher_h + 34.0 + 10.0 + top_card + 12.0;
    let voice_h = if recording { 0.0 } else { 54.0 + 12.0 };
    let inputs = st.sound.input_devices.len().max(1) as f32 * DEV_ROW + 4.0;
    if recording {
        head_and_card + 28.0 + inputs + 6.0
    } else {
        let outputs = st.sound.devices.len().max(1) as f32 * DEV_ROW + 4.0;
        head_and_card + voice_h + 28.0 + inputs + 12.0 + 28.0 + outputs + 6.0
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let Some(live) = st.active_live() else {
        return (W, 180.0);
    };
    let rec = live.is_recording();
    // Generous scrollable Call panel (~540 DIP max): shows Call card, Voice Mixer, and Speak into
    // right away with nothing fixed at the top, naturally shrinking if fewer devices exist!
    let full_h = PAD + body_content_height(st, rec) + PAD;
    let max_h = 540.0_f32.min(ctx.h - 28.0);
    (W, full_h.min(max_h))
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
    let st = ui.st;
    let a = ui.p.area().inset(PAD, PAD);
    let Some(live) = st.active_live() else {
        ui.empty(a, g::PHONE, tr("No active call"), "");
        return;
    };
    let rec = live.is_recording();
    ui.out.entrance = Some(Entrance::card(0));
    // Nothing stuck fixed at the top: entire Call panel scrolls smoothly together inside `Body`!
    ui.out.body = Some((a, body_content_height(st, rec).max(a.h)));
}

fn draw_call_header_and_card(ui: &mut Ui, a: &mut Rect, live: &LiveCall, rec: bool) {
    let (st, c) = (ui.st, ui.c);
    if super::home::draw_activity_switcher(ui, a) {
        a.cut_top(10.0);
    }

    let mut head = a.cut_top(34.0);
    if st.can_go_back() {
        ui.back_button(&mut head, Act::PanelBack);
    }
    ui.text(if rec { tr("Recording") } else { tr("Call") }, head, 19.0, 700, c.text);
    ui.section_break(a.y + 5.0);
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
    let now = std::time::Instant::now();
    let native = rec.then_some(st.native_recording.as_ref()).flatten();
    let paused = native.is_some_and(|n| n.paused);
    let elapsed_s = native
        .map(|n| n.elapsed(now).as_secs() as i64)
        .unwrap_or_else(|| live.elapsed_secs(now));
    let elapsed = countdown(elapsed_s);
    let timer_col = if paused {
        c.warn
    } else if rec {
        HANGUP_RED
    } else if st.sound.mic_muted {
        c.bad
    } else {
        c.good
    };
    if let Some(n) = native {
        let meta = format!("{} · {} fps", n.res_label, n.fps_target);
        let mw = (ui.p.measure(&meta, 10.6, 700).ceil() + 14.0).min(id_row.w * 0.52);
        let mp = id_row.cut_right(mw).center(mw, 22.0);
        ui.p.fill(mp, 11.0, c.well);
        ui.center(&meta, mp, 10.6, 700, c.dim);
        id_row.cut_right(6.0);
    }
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
        if native.is_some() {
            let (p_bg, p_fg) = if paused { (c.accent, c.on_accent) } else { (tile_bg, c.text) };
            let p_lbl = if paused { tr("Resume") } else { tr("Pause") };
            draw_action_tile(ui, cols[1], if paused { g::PLAY } else { g::PAUSE }, p_lbl, (p_bg, p_fg), Act::ToggleRecordPause, Some(paused));
        } else {
            draw_action_tile(ui, cols[1], g::EXTERNAL, tr("Open"), (tile_bg, c.text), Act::CallOpenApp, None);
        }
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

    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);
}

fn draw_voice_quick_card(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let on = st.cfg.voice.enabled;
    ui.card(r);
    // Full-card click & hover spot FIRST so hovering highlights the ENTIRE card and clicking anywhere
    // opens Voice Mixer; the nested Power toggle spot is emitted SECOND so `.rposition` routes it cleanly!
    ui.spot(r, tr("Voice Mixer"), c.card_radius, Act::OpenVoice);

    let mut inner = r.inset(14.0, 0.0);
    let ic = inner.cut_left(22.0);
    ui.p.icon(g::VOICE_MIXER, ic, 18.0, if on { VOICE_GREEN } else { c.dim });
    inner.cut_left(10.0);

    let tog_r = inner.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(tog_r, on, &c, true);
    ui.spot(tog_r, tr("Voice Mixer"), 11.0, Act::VoiceTogglePower).role = Role::Toggle(on);
    inner.cut_right(10.0);

    let sub = if on {
        st.cfg
            .voice
            .presets
            .iter()
            .find(|p| p.id == st.cfg.voice.active_preset)
            .map(|p| {
                if !p.custom {
                    p.name.split_whitespace().next().unwrap_or(&p.name).to_string()
                } else {
                    p.name.clone()
                }
            })
            .unwrap_or_default()
    } else {
        tr("Off").to_string()
    };

    if sub.is_empty() {
        ui.text(tr("Voice Mixer"), inner, 13.8, 700, c.text);
    } else {
        let sw = ui.p.measure(&sub, 12.2, 600).ceil() + 6.0;
        ui.right(&sub, inner.cut_right(sw.min(inner.w * 0.42)), 12.2, 600, c.dim);
        inner.cut_right(6.0);
        ui.text(tr("Voice Mixer"), inner, 13.8, 700, c.text);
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
    let Some(live) = st.active_live().cloned() else { return };
    let rec = live.is_recording();
    let mut a = ui.p.area();
    draw_call_header_and_card(ui, &mut a, &live, rec);
    if !rec {
        draw_voice_quick_card(ui, a.cut_top(54.0));
        ui.section_break(a.y + 6.0);
        a.cut_top(12.0);
    }
    draw_device_section(ui, &mut a, tr("Speak into"), &st.sound.input_devices, &st.sound.input_device, true);
    if !rec {
        ui.section_break(a.y + 6.0);
        a.cut_top(12.0);
        draw_device_section(ui, &mut a, tr("Listen on"), &st.sound.devices, &st.sound.device, false);
    }
}
