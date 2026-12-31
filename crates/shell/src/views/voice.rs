//! Clean, calm Coda Voice Mixer (`What::Voice` — Design Law compliant):
//! - **Screen 1 (`VoicePage::Mixer`)** with GPU-sliding + swipeable **`Input` | `Outputs`** deck:
//!   - **Input**: Microphone selector, compact **Inverted-T (`⊥`) Tone / Color XY Pad** (`Warm ↔ Bright`,
//!     vertical `Color`), calm 2-column studio mixer (tall vertical Mic Volume fader with embedded
//!     live level pulse on the left; `A1 Monitor`, `A2`, `B1 Virtual`, `B2` bus buttons on the right),
//!     compact **Push-to-Talk (PTT)** row (toggle + key/mouse button capture pill with live emerald glow),
//!     and deletable Presets strip at the bottom.
//!   - **Outputs**: Clean `A1`, `B1`, `A2`, `B2` output pickers + compact 1-App Audio Routing.
//! - **Screen 2 (`VoicePage::Fx`)**: Top Presets strip + GPU-gliding `Dynamics | Tone | Fun FX` tabs,
//!   calm obsidian cards with subtle neutral `c.line` hairlines, crisp `ui.section_break(y)` gaps,
//!   upgraded Gate/AI Denoise/Compressor + independent Fun FX (Ear Destroyer, Autotune, Pitch,
//!   Robot, Megaphone, Cave Reverb, Ping-Pong).
use super::ai::fit_line;
use crate::state::*;
use crate::ui::*;
use lumo_core::config::VoiceDspSettings;
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use std::rc::Rc;

const W: f32 = 420.0;
const H: f32 = 564.0;
const PAD: f32 = 16.0;

const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const SCALE_LABELS: [&str; 3] = ["Chrom", "Maj", "Min"];

pub fn size(_st: &State, ctx: Ctx) -> (f32, f32) {
    (W.min(ctx.w - 24.0), H.min(ctx.h - 44.0))
}

fn db_to_frac(db: f32) -> f32 {
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

fn norm(v: f32, lo: f32, hi: f32) -> f32 {
    ((v - lo) / (hi - lo).max(0.0001)).clamp(0.0, 1.0)
}

fn tab_label(t: VoiceTab) -> &'static str {
    match t {
        VoiceTab::Dynamics => tr("Dynamics"),
        VoiceTab::Tone => tr("Tone"),
        VoiceTab::Effects => tr("Fun FX"),
    }
}

fn any_fx_active(d: &VoiceDspSettings) -> bool {
    d.gate_on
        || d.denoise_on
        || d.deesser_on
        || d.compressor_on
        || d.voice_tone_on
        || d.tone_x.abs() > 0.04
        || d.tone_y > 0.04
        || d.air_exciter_on
        || d.sub_bass_on
        || d.eq_on
        || d.ping_pong_on
        || d.fun_fx.any_active()
}

fn active_preset_name(st: &State) -> &str {
    st.cfg
        .voice
        .presets
        .iter()
        .find(|p| p.id == st.cfg.voice.active_preset)
        .map_or(tr("Custom"), |p| p.name.as_str())
}

fn vk_key_label(vk: u32) -> String {
    match vk {
        0x04 => "Mouse3".into(),
        0x05 => "Mouse4".into(),
        0x06 => "Mouse5".into(),
        0x08 => "Bksp".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x10 | 0xA0 | 0xA1 => "Shift".into(),
        0x11 | 0xA2 | 0xA3 => "Ctrl".into(),
        0x12 | 0xA4 | 0xA5 => "Alt".into(),
        0x14 => "Caps".into(),
        0x20 => "Space".into(),
        0xC0 => "`".into(),
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        _ => format!("K{:02X}", vk & 0xFF),
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    match st.voice.page {
        VoicePage::Mixer => draw_mixer_chrome(ui, &mut a, c),
        VoicePage::Fx => draw_fx_chrome(ui, &mut a, c),
    }

    let total_h = body_height(st).max(a.h);
    ui.out.body = Some((a, total_h));
}

fn draw_mixer_chrome(ui: &mut Ui, a: &mut Rect, c: lumo_core::color::Palette) {
    let st = ui.st;
    let live_on = st.cfg.voice.enabled;
    let fx_on = st.cfg.voice.fx_enabled && any_fx_active(&st.cfg.voice.dsp);

    // Header: optional `<` Back + calm `g::VOICE_MIXER` + bold `Voice Mixer` + tight balanced `FX` pill + Power toggle.
    let mut head = a.cut_top(34.0);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);

    if st.can_go_back() {
        let back = head.cut_left(32.0).center(30.0, 30.0);
        ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
        ui.p.icon(g::LEFT, back, 15.0, c.text);
        ui.spot(back, tr("Back"), 15.0, Act::PanelBack).tip = Some(tr("Back").into());
        head.cut_left(8.0);
    }

    ui.p.icon(g::VOICE_MIXER, head.cut_left(22.0), 18.0, if live_on { c.text } else { c.dim });
    head.cut_left(8.0);

    let pwr_r = head.cut_right(44.0).center(42.0, 24.0);
    ui.p.toggle_switch(pwr_r, live_on, &c, true);
    ui.spot(pwr_r, tr("Voice Mixer"), 12.0, Act::VoiceTogglePower).role = Role::Toggle(live_on);
    head.cut_right(8.0);

    // Tight, symmetrically padded `FX` pill (zero awkward trailing whitespace!).
    let fx_lbl = tr("FX");
    let fx_text_w = ui.p.measure(fx_lbl, 11.8, 700).ceil();
    let fx_inner_w = 6.0 + 6.0 + fx_text_w;
    let fx_w = (fx_inner_w + 22.0).max(52.0);
    let fx_r = head.cut_right(fx_w).center(fx_w, 28.0);
    ui.p.fill(fx_r, 14.0, c.card);
    ui.p.stroke(fx_r, 14.0, 1.0, c.line);
    let mut fx_in = fx_r.center(fx_inner_w, fx_r.h);
    let dot_slot = fx_in.cut_left(6.0);
    ui.p.circle(dot_slot.cx(), dot_slot.cy(), 3.0, if fx_on { c.good } else { c.faint });
    fx_in.cut_left(6.0);
    ui.text(fx_lbl, fx_in, 11.8, 700, c.text);
    ui.spot(fx_r, tr("Voice FX"), 14.0, Act::VoiceSetPage(VoicePage::Fx)).tip = Some(tr("Voice FX").into());
    head.cut_right(8.0);

    ui.text(tr("Voice Mixer"), head, 17.5, 800, c.text);

    // GPU-sliding `Input` | `Outputs` segmented deck switcher (also swipeable left/right!).
    let slides = [
        (tr("Input").to_string(), st.voice.mixer_slide == VoiceMixerSlide::Input, Act::VoiceSetMixerSlide(VoiceMixerSlide::Input)),
        (tr("Outputs").to_string(), st.voice.mixer_slide == VoiceMixerSlide::Outputs, Act::VoiceSetMixerSlide(VoiceMixerSlide::Outputs)),
    ];
    ui.segments(a.cut_top(32.0), &slides);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);

    if let Some(err) = &st.voice.error {
        let eb = a.cut_top(26.0);
        a.cut_top(8.0);
        ui.p.fill(eb, 10.0, c.bad.alpha(if c.dark { 0.16 } else { 0.12 }));
        ui.text(&fit_line(ui, err, eb.w - 16.0, 11.2, 600), eb.inset(8.0, 0.0), 11.2, 600, c.bad);
    }
}

fn draw_fx_chrome(ui: &mut Ui, a: &mut Rect, c: lumo_core::color::Palette) {
    let st = ui.st;
    let fx_master = st.cfg.voice.fx_enabled;

    // Header: `<` Back (returns to Mixer) + bold "Voice FX" + active preset chip + Master FX bypass toggle.
    let mut head = a.cut_top(34.0);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);

    let back = head.cut_left(32.0).center(30.0, 30.0);
    ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
    ui.p.icon(g::LEFT, back, 15.0, c.text);
    ui.spot(back, tr("Back"), 15.0, Act::PanelBack).tip = Some(tr("Back").into());
    head.cut_left(10.0);

    let pwr_r = head.cut_right(44.0).center(42.0, 24.0);
    ui.p.toggle_switch(pwr_r, fx_master, &c, true);
    ui.spot(pwr_r, tr("Voice FX"), 12.0, Act::VoiceToggleFxMaster).role = Role::Toggle(fx_master);
    head.cut_right(8.0);

    let pname = active_preset_name(st);
    let pw = (ui.p.measure(pname, 11.2, 700).ceil() + 20.0).clamp(50.0, 114.0);
    let pr = head.cut_right(pw).center(pw, 24.0);
    ui.p.fill(pr, 12.0, c.card);
    ui.p.stroke(pr, 12.0, 1.0, c.line);
    ui.center(&fit_line(ui, pname, pr.w - 10.0, 11.2, 700), pr.inset(5.0, 0.0), 11.2, 700, c.dim);
    head.cut_right(8.0);

    ui.text(tr("Voice FX"), head, 17.5, 800, c.text);

    // Top Presets strip right in FX chrome so presets are always 1 click away!
    draw_preset_strip(ui, a);

    // Smooth GPU sliding segmented tabs (`Dynamics` | `Tone` | `Fun FX`).
    let tabs: Vec<(String, bool, Act)> = VoiceTab::ALL
        .iter()
        .map(|&t| (tab_label(t).to_string(), st.voice.section == t, Act::VoiceSetTab(t)))
        .collect();
    ui.segments(a.cut_top(34.0), &tabs);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);
}

fn draw_preset_strip(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut row = a.cut_top(26.0);
    a.cut_top(10.0);

    if st.cfg.voice.presets.is_empty() {
        let lbl = tr("Save preset");
        let bw = (ui.p.measure(lbl, 11.4, 700).ceil() + 34.0).min(row.w);
        let btn = rect(row.x, row.y, bw, 26.0);
        ui.p.fill(btn, 13.0, if st.voice.creating_preset { c.accent } else { c.card });
        ui.p.stroke(btn, 13.0, 1.0, if st.voice.creating_preset { c.accent } else { c.line });
        let fg = if st.voice.creating_preset { c.on_accent } else { c.text };
        let mut bi = btn.inset(10.0, 0.0);
        ui.p.icon(g::PLUS, bi.cut_left(14.0), 12.0, fg);
        bi.cut_left(5.0);
        ui.text(lbl, bi, 11.4, 700, fg);
        let act = if st.voice.creating_preset { Act::VoiceSavePresetCancel } else { Act::VoiceSavePresetStart };
        ui.spot(btn, lbl, 13.0, act);
    } else {
        let plus_r = row.cut_right(26.0).center(26.0, 26.0);
        ui.p.circle(plus_r.cx(), plus_r.cy(), 13.0, if st.voice.creating_preset { c.accent } else { c.card });
        ui.p.icon(g::PLUS, plus_r, 13.0, if st.voice.creating_preset { c.on_accent } else { c.text });
        let act = if st.voice.creating_preset { Act::VoiceSavePresetCancel } else { Act::VoiceSavePresetStart };
        ui.spot(plus_r, tr("Save preset"), 13.0, act).tip = Some(tr("Save preset").into());
        row.cut_right(5.0);

        let mut x = row.x;
        for preset in &st.cfg.voice.presets {
            let rem = row.right() - x;
            if rem < 48.0 {
                break;
            }
            let on = st.cfg.voice.active_preset == preset.id;
            let short_name = if st.cfg.voice.presets.len() >= 4 && !preset.custom {
                preset.name.split_whitespace().next().unwrap_or(&preset.name)
            } else {
                preset.name.as_str()
            };
            let w = (ui.p.measure(short_name, 11.2, 600).ceil() + 36.0).min(rem).min(112.0);
            let pill = rect(x, row.y, w, 26.0);
            ui.p.fill(pill, 13.0, if on { c.raised } else { c.card });
            ui.p.stroke(pill, 13.0, 1.0, if on { c.accent.alpha(0.55) } else { c.line });
            ui.spot(pill, &preset.name, 13.0, Act::VoiceSelectPreset(preset.id.clone())).role = Role::Radio(on);

            let text_r = rect(pill.x + 9.0, pill.y, (pill.w - 25.0).max(16.0), pill.h);
            let fitted = fit_line(ui, short_name, text_r.w, 11.2, if on { 700 } else { 500 });
            ui.text(&fitted, text_r, 11.2, if on { 700 } else { 500 }, if on { c.text } else { c.dim });
            let xr = rect(pill.right() - 19.0, pill.cy() - 7.5, 15.0, 15.0);
            ui.p.icon(g::CLOSE, xr, 9.5, c.faint);
            ui.spot(xr, tr("Delete"), 7.5, Act::VoiceDeletePreset(preset.id.clone())).tip = Some(tr("Delete").into());
            x += w + 5.0;
        }
    }

    if st.voice.creating_preset {
        let mut form = a.cut_top(34.0);
        a.cut_top(8.0);
        let save_w = (ui.p.measure(tr("Save"), 12.0, 700).ceil() + 24.0).max(60.0);
        let sb = form.cut_right(save_w).center(save_w, 30.0);
        ui.p.fill(sb, 15.0, c.accent);
        ui.center(tr("Save"), sb, 12.0, 700, c.on_accent);
        ui.spot(sb, tr("Save"), 15.0, Act::VoiceSavePresetSubmit);
        form.cut_right(6.0);
        ui.field(form, Field::VoicePresetName, tr("Preset name"), None, 12.5);
    }
}

fn body_height(st: &State) -> f32 {
    match st.voice.page {
        VoicePage::Mixer => match st.voice.mixer_slide {
            VoiceMixerSlide::Input => {
                let form_h = if st.voice.creating_preset { 42.0 } else { 0.0 };
                // Mic bar (34+8) + Inverted-T Tone XY Pad (72+8) + Studio Mixer Card (224+8) + PTT card (46+10) + Presets (36) + pad
                34.0 + 8.0 + 72.0 + 8.0 + 224.0 + 8.0 + 46.0 + 10.0 + 36.0 + form_h + 8.0
            }
            VoiceMixerSlide::Outputs => {
                let has_virtual = st.voice.devices.iter().any(|d| !d.is_input && d.is_virtual);
                let out_card_h = 28.0
                    + 4.0 * 38.0
                    + if st.cfg.voice.send_a1 { 48.0 } else { 0.0 }
                    + if !has_virtual { 36.0 } else { 0.0 }
                    + 14.0;
                let app_rows = st.voice.routable_apps.len().min(4);
                let app_card_h = 30.0 + 30.0 + app_rows as f32 * 32.0 + 50.0 + 16.0;
                let form_h = if st.voice.creating_preset { 42.0 } else { 0.0 };
                out_card_h + 10.0 + app_card_h + 12.0 + 28.0 + form_h + 8.0
            }
        },
        VoicePage::Fx => match st.voice.section {
            // Gate (154) + AI Denoise (84) + De-Esser (80) + Compressor (242) + gaps
            VoiceTab::Dynamics => 154.0 + 84.0 + 80.0 + 242.0 + 3.0 * 8.0 + 14.0,
            // 3-Band EQ (196) + Voice Tone (146) + Air Exciter (196) + Sub-Bass (196) + gaps
            VoiceTab::Tone => 196.0 + 146.0 + 196.0 + 196.0 + 3.0 * 8.0 + 14.0,
            // Ear Destroyer (88) + Autotune (160) + Pitch (88) + Bitcrusher (88) + Chopper (136)
            // + Demon Choir (136) + Jet Flanger (136) + Alien Wah (136) + Robot (136)
            // + Megaphone (88) + Cave Reverb (136) + Ping-Pong (188) + 11 gaps (88) + pad
            VoiceTab::Effects => 88.0 + 160.0 + 88.0 + 88.0 + 136.0 + 136.0 + 136.0 + 136.0 + 136.0 + 88.0 + 136.0 + 188.0 + 11.0 * 8.0 + 16.0,
        },
    }
}

pub fn body(ui: &mut Ui) {
    match ui.st.voice.page {
        VoicePage::Mixer => match ui.st.voice.mixer_slide {
            VoiceMixerSlide::Input => draw_input_slide(ui),
            VoiceMixerSlide::Outputs => draw_outputs_slide(ui),
        },
        VoicePage::Fx => match ui.st.voice.section {
            VoiceTab::Dynamics => draw_dynamics_tab(ui),
            VoiceTab::Tone => draw_tone_tab(ui),
            VoiceTab::Effects => draw_effects_tab(ui),
        },
    }
}

fn dsp_act(f: impl Fn(&mut VoiceDspSettings) + 'static) -> Act {
    Act::VoiceSetDsp(Rc::new(f))
}

fn next_device_id(devs: &[&lumo_platform::voice::AudioDevice], current: &str, allow_empty: bool) -> String {
    if devs.is_empty() {
        return String::new();
    }
    if current.is_empty() {
        return devs[0].id.clone();
    }
    if let Some(pos) = devs.iter().position(|d| d.id == current) {
        if pos + 1 < devs.len() {
            devs[pos + 1].id.clone()
        } else if allow_empty {
            String::new()
        } else {
            devs[0].id.clone()
        }
    } else {
        devs[0].id.clone()
    }
}

fn resolved_device_name<'a>(
    devs: &'a [&'a lumo_platform::voice::AudioDevice],
    id: &str,
    prefer_virtual: bool,
    allow_unassigned: bool,
) -> (String, bool) {
    if !id.is_empty() {
        if let Some(d) = devs.iter().find(|d| d.id == id) {
            return (d.name.clone(), d.is_virtual);
        }
    }
    if allow_unassigned {
        return (tr("Unassigned").to_string(), false);
    }
    if prefer_virtual {
        if let Some(d) = devs.iter().find(|d| d.is_virtual) {
            return (d.name.clone(), true);
        }
    }
    if let Some(d) = devs.iter().find(|d| d.is_default && !d.is_virtual).or_else(|| devs.first()) {
        return (d.name.clone(), d.is_virtual);
    }
    (tr("Default device").to_string(), false)
}

/// Inverted-T (`⊥`) Tone / Color XY Pad (`tone_x: -1..1`, `tone_y: 0..1`).
/// Draggable via `Act::Slide(Slide::VoiceTonePad)`; right-click or Reset chip returns to `(0, 0)`.
fn draw_tone_xy_pad(ui: &mut Ui, card: Rect) {
    let (st, c) = (ui.st, ui.c);
    let tx = st.cfg.voice.dsp.tone_x.clamp(-1.0, 1.0);
    let ty = st.cfg.voice.dsp.tone_y.clamp(0.0, 1.0);
    let active = tx.abs() > 0.03 || ty > 0.03;

    ui.card(card);
    ui.p.stroke(card, c.card_radius, 1.0, c.line);

    let pad = card.inset(14.0, 10.0);
    // Emit the 2D pad spot FIRST so a tiny Reset chip (when active) sits cleanly above via `.rposition`.
    let s = ui.spot(card, tr("Voice Tone"), c.card_radius, Act::Slide(Slide::VoiceTonePad));
    s.role = Role::Slider;
    s.glow = None;
    s.alt = Act::VoiceTonePadReset;
    s.value = ((tx + 1.0) * 0.5).clamp(0.0, 1.0);
    s.tip = Some(format!("{} ↔ {} · {}", tr("Warm"), tr("Bright"), tr("Color")));

    // Subtle Inverted-T (`⊥`) hairline axes: horizontal baseline at bottom + vertical center stem up to `Color`.
    let base_y = pad.bottom() - 10.0;
    let stem_top = pad.y + 13.0;
    let cx = pad.cx();
    let x_lo = pad.x + 42.0;
    let x_hi = pad.right() - 46.0;
    let axis_col = c.text.alpha(if c.dark { 0.16 } else { 0.18 });

    // Horizontal base bar (`Warm` <-> `Bright`)
    ui.p.fill(rect(x_lo, base_y - 0.75, (x_hi - x_lo).max(20.0), 1.5), 0.75, axis_col);
    // Vertical center stem (`Color`)
    ui.p.fill(rect(cx - 0.75, stem_top, 1.5, (base_y - stem_top).max(12.0)), 0.75, axis_col);
    // Origin tick dot
    ui.p.circle(cx, base_y, 2.5, c.faint.alpha(0.55));

    // Axis labels (concise, generous width, zero overflow in EN/ES/DE).
    ui.center(tr("Color"), rect(cx - 56.0, pad.y - 2.0, 112.0, 14.0), 10.2, 700, if ty > 0.08 { c.accent } else { c.faint });
    ui.text(tr("Warm"), rect(pad.x, base_y - 8.0, 40.0, 16.0), 10.2, 600, if tx < -0.08 { c.warn } else { c.faint });
    ui.right(tr("Bright"), rect(pad.right() - 44.0, base_y - 8.0, 44.0, 16.0), 10.2, 600, if tx > 0.08 { c.accent } else { c.faint });

    // Draggable luminous dot positioned at `(tx, ty)` mapped across the pad interior.
    let dot_x = x_lo + ((tx + 1.0) * 0.5) * (x_hi - x_lo).max(20.0);
    let dot_y = base_y - ty * (base_y - stem_top).max(12.0);
    let halo_col = if tx < -0.15 {
        c.warn
    } else if tx > 0.15 || ty > 0.15 {
        c.accent
    } else {
        c.text
    };
    if active {
        ui.p.circle(dot_x, dot_y, 12.0, halo_col.alpha(if c.dark { 0.22 } else { 0.16 }));
    } else {
        ui.p.circle(dot_x, dot_y, 9.0, c.text.alpha(if c.dark { 0.10 } else { 0.08 }));
    }
    let dot_fill = if c.dark { lumo_core::color::Color::WHITE } else { lumo_core::color::rgb(0x141418) };
    ui.p.circle(dot_x, dot_y, 5.5, dot_fill);
    ui.p.stroke(rect(dot_x - 5.5, dot_y - 5.5, 11.0, 11.0), 5.5, 1.2, if active { halo_col } else { c.line });

    // Subtle right-corner Reset icon when moved off origin.
    if active {
        let rr = rect(card.right() - 28.0, card.y + 6.0, 22.0, 22.0);
        ui.p.circle(rr.cx(), rr.cy(), 10.0, c.well);
        ui.p.icon(g::REFRESH, rr, 10.5, c.dim);
        ui.spot(rr, tr("Reset"), 10.0, Act::VoiceTonePadReset).tip = Some(tr("Reset").into());
    }
}

/// Compact Push-to-Talk (PTT) strip on the Input page: toggle + key capture pill with live emerald glow.
fn draw_ptt_row(ui: &mut Ui, card: Rect) {
    let (st, c) = (ui.st, ui.c);
    let enabled = st.cfg.voice.ptt_enabled;
    let capturing = st.voice_ptt_capturing;
    let live = enabled && st.voice_ptt_active;

    ui.card(card);
    ui.p.stroke(card, c.card_radius, 1.0, if live { c.good.alpha(0.55) } else { c.line });
    let mut inner = card.inset(12.0, 0.0);

    // Toggle switch right
    let tog = inner.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(tog, enabled, &c, true);
    ui.spot(tog, tr("Push to talk"), 11.0, Act::VoicePttToggle).role = Role::Toggle(enabled);
    inner.cut_right(8.0);

    // Clickable key capture pill (`V` / `Mouse4` / `Press key...`)
    let key_txt = if capturing {
        tr("Press key...").to_string()
    } else {
        vk_key_label(st.cfg.voice.ptt_vk)
    };
    let kw = (ui.p.measure(&key_txt, 11.4, 700).ceil() + 24.0).clamp(52.0, 124.0);
    let kr = inner.cut_right(kw).center(kw, 26.0);
    let kbg = if capturing {
        c.accent.alpha(if c.dark { 0.22 } else { 0.14 })
    } else if live {
        c.good.alpha(if c.dark { 0.24 } else { 0.16 })
    } else {
        c.well
    };
    let kfg = if capturing {
        c.accent
    } else if live {
        c.good
    } else if enabled {
        c.text
    } else {
        c.dim
    };
    ui.p.fill(kr, 13.0, kbg);
    ui.p.stroke(kr, 13.0, 1.0, if capturing { c.accent } else if live { c.good } else { c.line });
    ui.center(&fit_line(ui, &key_txt, kr.w - 10.0, 11.4, 700), kr.inset(5.0, 0.0), 11.4, 700, kfg);
    ui.spot(kr, tr("Hold key"), 13.0, Act::VoicePttCaptureStart).tip = Some(tr("Hold key").into());
    inner.cut_right(8.0);

    // Left icon + title
    ui.p.icon(g::PTT, inner.cut_left(18.0), 15.0, if live { c.good } else if enabled { c.text } else { c.dim });
    inner.cut_left(8.0);
    ui.text(&fit_line(ui, tr("Push to talk"), inner.w, 12.6, 700), inner, 12.6, 700, if enabled { c.text } else { c.dim });
}

/// Slide 1 (`VoiceMixerSlide::Input`): Mic selector, Inverted-T Tone XY Pad, calm 2-column studio mixer,
/// compact Push-to-Talk row, and deletable Presets strip at the bottom.
fn draw_input_slide(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let v = &st.cfg.voice;
    let m = &st.voice.meters;
    let active = v.enabled;
    let inputs: Vec<_> = st.voice.devices.iter().filter(|d| d.is_input).collect();

    // 1. Microphone dropdown + Refresh circle.
    let mut in_bar = a.cut_top(34.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    let ref_r = in_bar.cut_right(32.0).center(30.0, 30.0);
    ui.p.circle(ref_r.cx(), ref_r.cy(), 15.0, c.card);
    ui.p.icon(g::REFRESH, ref_r, 14.0, c.dim);
    ui.spot(ref_r, tr("Refresh"), 15.0, Act::VoiceRefreshDevices).tip = Some(tr("Refresh").into());
    in_bar.cut_right(6.0);

    ui.p.fill(in_bar, 11.0, c.card);
    ui.p.stroke(in_bar, 11.0, 1.0, c.line);
    let (in_name, _) = resolved_device_name(&inputs, &v.input_device, false, false);
    let next_in = next_device_id(&inputs, &v.input_device, false);
    if !next_in.is_empty() {
        ui.spot(in_bar, &in_name, 11.0, Act::VoiceSelectInput(next_in)).tip = Some(in_name.clone());
    }
    let mut ir = in_bar.inset(11.0, 0.0);
    ui.p.icon(g::MIC, ir.cut_left(18.0), 14.5, c.dim);
    ir.cut_left(8.0);
    if inputs.len() > 1 {
        ui.p.icon(g::DOWN, ir.cut_right(14.0), 12.0, c.dim);
        ir.cut_right(4.0);
    }
    ui.text(&fit_line(ui, &in_name, ir.w, 12.4, 600), ir, 12.4, 600, c.text);

    // 2. Compact Inverted-T (`⊥`) Tone / Color XY Pad directly under the Input device selector.
    let pad_card = a.cut_top(72.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_tone_xy_pad(ui, pad_card);

    // 3. Calm 2-column studio mixer card (vertical fader on left, 4 bus buttons on right).
    let card = a.cut_top(224.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    ui.card(card);
    ui.p.stroke(card, c.card_radius, 1.0, c.line);
    let mut inner = card.inset(16.0, 14.0);

    // LEFT COLUMN: Refined vertical Mic Volume fader (`+dB` on top, clean breathing room below).
    let mut left = inner.cut_left(104.0);
    inner.cut_left(14.0);

    let gain_txt = format!("{:+.1} dB", v.input_gain_db);
    ui.center(&gain_txt, left.cut_top(20.0), 12.8, 700, c.text);
    left.cut_top(8.0);
    left.cut_bottom(4.0);

    let fader_w = 28.0;
    let fader_rad = fader_w * 0.5;
    let fader_r = left.center(fader_w, left.h);
    let gain_norm = norm(v.input_gain_db, -24.0, 18.0);
    let in_level = if active { db_to_frac(m.in_db) } else { 0.0 };

    for t in [0.16_f32, 0.38, 0.60, 0.82] {
        let ty = fader_r.bottom() - fader_r.h * t;
        ui.p.fill(rect(fader_r.x - 8.0, ty - 0.5, 4.0, 1.0), 0.5, c.faint.alpha(0.38));
        ui.p.fill(rect(fader_r.right() + 4.0, ty - 0.5, 4.0, 1.0), 0.5, c.faint.alpha(0.38));
    }

    ui.p.fill(fader_r, fader_rad, c.track);
    ui.p.stroke(fader_r, fader_rad, 1.0, c.line);

    let inner_well = fader_r.inset(2.0, 2.0);
    let inner_rad = (inner_well.w * 0.5).max(4.0);
    let pulse_h = (inner_well.h * in_level).clamp(0.0, inner_well.h);
    if pulse_h > 4.0 {
        let pulse_r = rect(inner_well.x, inner_well.bottom() - pulse_h, inner_well.w, pulse_h);
        let pulse_col = if in_level > 0.90 { c.bad } else { c.accent };
        ui.p.fill(pulse_r, inner_rad, pulse_col.alpha(if c.dark { 0.22 } else { 0.16 }));
    }

    let fill_h = (inner_well.h * gain_norm).clamp(inner_well.w, inner_well.h);
    let fill_r = rect(inner_well.x, inner_well.bottom() - fill_h, inner_well.w, fill_h);
    ui.p.fill(fill_r, inner_rad, c.accent.alpha(if c.dark { 0.88 } else { 0.85 }));

    let thumb_y = (inner_well.bottom() - inner_well.h * gain_norm).clamp(inner_well.y + 8.0, inner_well.bottom() - 8.0);
    let thumb = rect(fader_r.cx() - 16.0, thumb_y - 7.0, 32.0, 14.0);
    let thumb_bg = if c.dark { lumo_core::color::Color::WHITE } else { lumo_core::color::rgb(0x18181b) };
    let thumb_grip = if c.dark { lumo_core::color::rgb(0x18181b).alpha(0.42) } else { lumo_core::color::Color::WHITE.alpha(0.65) };
    ui.p.fill(thumb, 7.0, thumb_bg);
    ui.p.stroke(thumb, 7.0, 1.0, c.line);
    ui.p.fill(rect(thumb.cx() - 6.0, thumb.cy() - 0.75, 12.0, 1.5), 0.75, thumb_grip);

    let s = ui.spot(fader_r.inset(-10.0, 0.0), tr("Mic Volume"), fader_rad, Act::Slide(Slide::VoiceInputGainDb));
    s.role = Role::Slider;
    s.glow = None;
    s.value = gain_norm;

    // RIGHT COLUMN: Calm, vertically balanced `Route to` + 4 compact bus buttons.
    let mut right = inner;
    let buses: [(u8, &str, &str, bool, bool); 4] = [
        (0, "A1", tr("Monitor"), v.send_a1, active && m.bus_active[0]),
        (1, "A2", tr("Output 2"), v.send_a2, active && m.bus_active[1]),
        (2, "B1", tr("Virtual Mic"), v.send_b1, active && m.bus_active[2]),
        (3, "B2", tr("Virtual 2"), v.send_b2, active && m.bus_active[3]),
    ];
    let stack_h = 16.0 + 8.0 + 4.0 * 35.0 + 3.0 * 7.0;
    let top_pad = ((right.h - stack_h) * 0.5).max(0.0);
    right.cut_top(top_pad);
    ui.text(tr("Route to"), right.cut_top(16.0), 11.4, 700, c.faint);
    right.cut_top(8.0);

    for (idx, (bus_idx, tag, label, on, live_bus)) in buses.into_iter().enumerate() {
        let btn = right.cut_top(35.0);
        if idx < 3 {
            right.cut_top(7.0);
        }
        let bg = if on { c.raised } else { c.well };
        ui.p.fill(btn, 11.0, bg);
        ui.p.stroke(btn, 11.0, 1.0, if on { c.accent.alpha(0.55) } else { c.line });
        let mut bi = btn.inset(11.0, 0.0);
        let dot_col = if live_bus {
            c.good
        } else if on {
            c.accent
        } else {
            c.faint.alpha(0.45)
        };
        ui.p.circle(bi.x + 3.5, bi.cy(), 3.0, dot_col);
        bi.cut_left(13.0);
        let tag_w = ui.p.measure(tag, 11.4, 700).ceil() + 7.0;
        ui.text(tag, bi.cut_left(tag_w), 11.4, 700, if on { c.text } else { c.dim });
        ui.text(&fit_line(ui, label, bi.w, 12.0, if on { 600 } else { 500 }), bi, 12.0, if on { 600 } else { 500 }, if on { c.text } else { c.dim });
        ui.spot(btn, &format!("{tag} {label}"), 11.0, Act::VoiceToggleBus(bus_idx)).role = Role::Toggle(on);
    }

    // 4. Compact Push-to-Talk (PTT) card.
    let ptt_card = a.cut_top(46.0);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);
    draw_ptt_row(ui, ptt_card);

    // 5. Compact deletable Presets strip cleanly at the bottom.
    draw_preset_strip(ui, &mut a);
}

/// Slide 2 (`VoiceMixerSlide::Outputs`): Clean A1/B1/A2/B2 output pickers + compact 1-App Audio Routing.
fn draw_outputs_slide(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let v = &st.cfg.voice;
    let m = &st.voice.meters;
    let active = v.enabled;

    let outputs: Vec<_> = st.voice.devices.iter().filter(|d| !d.is_input).collect();
    let hw_outputs: Vec<_> = outputs.iter().copied().filter(|d| !d.is_virtual).collect();
    let has_virtual = outputs.iter().any(|d| d.is_virtual);

    // Card 1: Outputs (`A1`, `B1`, `A2`, `B2`).
    let out_card_h = 28.0
        + 4.0 * 38.0
        + if v.send_a1 { 48.0 } else { 0.0 }
        + if !has_virtual { 36.0 } else { 0.0 }
        + 14.0;
    let out_card = a.cut_top(out_card_h);
    ui.section_break(a.y + 5.0);
    a.cut_top(10.0);
    ui.card(out_card);
    ui.p.stroke(out_card, c.card_radius, 1.0, c.line);
    let mut oc = out_card.inset(13.0, 10.0);
    ui.text(tr("Outputs"), oc.cut_top(20.0), 12.2, 700, c.dim);
    oc.cut_top(4.0);

    let a1_pool = if hw_outputs.is_empty() { &outputs } else { &hw_outputs };
    let (a1_name, _) = resolved_device_name(a1_pool, &v.out_a1_device, false, false);
    let next_a1 = next_device_id(a1_pool, &v.out_a1_device, false);
    draw_output_bus_row(ui, oc.cut_top(38.0), "A1", &a1_name, v.send_a1, active && m.bus_active[0], false, Act::VoiceSelectOutput { bus: 0, id: next_a1 });

    if v.send_a1 {
        oc.cut_top(4.0);
        draw_compact_slider_row(
            ui,
            &mut oc,
            tr("Monitor Gain"),
            &format!("{}%", (v.monitor_gain * 100.0).round() as i32),
            norm(v.monitor_gain, 0.0, 2.0),
            Slide::VoiceMonitorGain,
        );
    }

    let (b1_name, b1_virt) = resolved_device_name(&outputs, &v.out_b1_device, true, false);
    let next_b1 = next_device_id(&outputs, &v.out_b1_device, false);
    draw_output_bus_row(ui, oc.cut_top(38.0), "B1", &b1_name, v.send_b1, active && m.bus_active[2], b1_virt, Act::VoiceSelectOutput { bus: 2, id: next_b1 });

    if !has_virtual {
        oc.cut_top(4.0);
        let btn = oc.cut_top(30.0);
        ui.p.fill(btn, 15.0, c.accent.alpha(if c.dark { 0.18 } else { 0.12 }));
        ui.center(tr("Install virtual cable"), btn, 11.8, 700, c.accent);
        ui.spot(btn, tr("Install virtual cable"), 15.0, Act::VoiceInstallVirtualCable);
    }

    let (a2_name, _) = resolved_device_name(a1_pool, &v.out_a2_device, false, true);
    let next_a2 = next_device_id(a1_pool, &v.out_a2_device, true);
    draw_output_bus_row(ui, oc.cut_top(38.0), "A2", &a2_name, v.send_a2, active && m.bus_active[1], false, Act::VoiceSelectOutput { bus: 1, id: next_a2 });

    let (b2_name, b2_virt) = resolved_device_name(&outputs, &v.out_b2_device, true, true);
    let next_b2 = next_device_id(&outputs, &v.out_b2_device, true);
    draw_output_bus_row(ui, oc.cut_top(38.0), "B2", &b2_name, v.send_b2, active && m.bus_active[3], b2_virt, Act::VoiceSelectOutput { bus: 3, id: next_b2 });

    // Card 2: Compact 1-App Audio Routing.
    let app_rows = st.voice.routable_apps.len().min(4);
    let app_card_h = 30.0 + 30.0 + app_rows as f32 * 32.0 + 50.0 + 16.0;
    let app_card = a.cut_top(app_card_h);
    ui.card(app_card);
    ui.p.stroke(app_card, c.card_radius, 1.0, c.line);
    let mut ac = app_card.inset(13.0, 10.0);

    let mut ah = ac.cut_top(24.0);
    let b1_app_r = ah.cut_right(36.0).center(34.0, 22.0);
    ui.p.fill(b1_app_r, 11.0, if v.app_send_b1 { c.raised } else { c.well });
    ui.p.stroke(b1_app_r, 11.0, 1.0, if v.app_send_b1 { c.accent.alpha(0.55) } else { c.line });
    ui.center("B1", b1_app_r, 10.8, 700, if v.app_send_b1 { c.text } else { c.dim });
    ui.spot(b1_app_r, "B1", 11.0, Act::VoiceToggleAppBus(1)).role = Role::Toggle(v.app_send_b1);
    ah.cut_right(5.0);

    let a1_app_r = ah.cut_right(36.0).center(34.0, 22.0);
    ui.p.fill(a1_app_r, 11.0, if v.app_send_a1 { c.raised } else { c.well });
    ui.p.stroke(a1_app_r, 11.0, 1.0, if v.app_send_a1 { c.accent.alpha(0.55) } else { c.line });
    ui.center("A1", a1_app_r, 10.8, 700, if v.app_send_a1 { c.text } else { c.dim });
    ui.spot(a1_app_r, "A1", 11.0, Act::VoiceToggleAppBus(0)).role = Role::Toggle(v.app_send_a1);
    ah.cut_right(8.0);
    ui.text(tr("App Audio"), ah, 12.2, 700, c.dim);
    ac.cut_top(4.0);

    let off_row = ac.cut_top(28.0);
    let off_on = v.routed_app.is_none();
    if off_on {
        ui.p.fill(off_row, 9.0, c.raised);
    }
    ui.spot(off_row, tr("Off (mic only)"), 9.0, Act::VoiceSelectRoutedApp(None)).role = Role::Radio(off_on);
    ui.text(
        tr("Off (mic only)"),
        off_row.inset(8.0, 0.0),
        11.8,
        if off_on { 700 } else { 500 },
        if off_on { c.text } else { c.dim },
    );

    for app in st.voice.routable_apps.iter().take(4) {
        let row = ac.cut_top(32.0);
        let on = v.routed_app.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(&app.exe));
        if on {
            ui.p.fill(row.inset(0.0, 2.0), 9.0, c.raised);
        }
        ui.spot(row, &app.name, 9.0, Act::VoiceSelectRoutedApp(Some(app.exe.clone()))).role = Role::Radio(on);
        let mut r = row.inset(8.0, 0.0);
        ui.p.circle(r.x + 4.0, r.cy(), 3.0, if app.active { c.good } else { c.faint });
        r.cut_left(14.0);
        if on {
            ui.p.icon(g::CHECK, r.cut_right(16.0), 13.0, c.accent);
        }
        ui.text(&fit_line(ui, &app.name, r.w, 12.0, if on { 700 } else { 500 }), r, 12.0, if on { 700 } else { 500 }, c.text);
    }
    ac.cut_top(6.0);
    draw_compact_slider_row(
        ui,
        &mut ac,
        tr("App Mix Gain"),
        &format!("{}%", (v.routed_app_gain * 100.0).round() as i32),
        norm(v.routed_app_gain, 0.0, 1.5),
        Slide::VoiceRoutedAppGain,
    );
    ui.section_break(a.y + 6.0);
    a.cut_top(12.0);
    draw_preset_strip(ui, &mut a);
}

#[allow(clippy::too_many_arguments)]
fn draw_output_bus_row(
    ui: &mut Ui,
    r: Rect,
    tag: &str,
    name: &str,
    bus_on: bool,
    live: bool,
    is_virtual: bool,
    act: Act,
) {
    let c = ui.c;
    let mut row = r.inset(0.0, 3.0);
    let tag_r = row.cut_left(30.0).center(28.0, 22.0);
    ui.p.fill(tag_r, 7.0, if bus_on { c.raised } else { c.well });
    ui.p.stroke(tag_r, 7.0, 1.0, if live { c.good.alpha(0.55) } else { c.line });
    ui.center(tag, tag_r, 10.8, 700, if bus_on { c.text } else { c.dim });
    row.cut_left(8.0);

    ui.p.fill(row, 10.0, c.well);
    ui.p.stroke(row, 10.0, 1.0, c.line);
    ui.spot(row, &format!("{tag}: {name}"), 10.0, act).tip = Some(name.to_string());

    let mut ir = row.inset(9.0, 0.0);
    ui.p.icon(g::DOWN, ir.cut_right(14.0), 11.5, c.dim);
    ir.cut_right(4.0);
    if is_virtual {
        let vw = ui.p.measure(tr("Virtual"), 9.8, 700).ceil() + 12.0;
        let vp = ir.cut_right(vw).center(vw, 18.0);
        ui.p.fill(vp, 9.0, c.good.alpha(if c.dark { 0.16 } else { 0.12 }));
        ui.center(tr("Virtual"), vp, 9.8, 700, c.good);
        ir.cut_right(5.0);
    }
    let dim_name = name == tr("Unassigned");
    ui.text(
        &fit_line(ui, name, ir.w, 12.0, if dim_name { 500 } else { 600 }),
        ir,
        12.0,
        if dim_name { 500 } else { 600 },
        if dim_name { c.faint } else { c.text },
    );
}

/// Calm obsidian FX card with subtle neutral `c.line` hairline (ZERO neon borders per Design Law!).
fn draw_fx_card_frame(ui: &Ui, r: Rect) {
    let c = ui.c;
    ui.card(r);
    ui.p.stroke(r, c.card_radius, 1.0, c.line);
}

#[allow(clippy::too_many_arguments)]
fn draw_fx_card_header(ui: &mut Ui, inner: &mut Rect, icon: Option<char>, title: &str, readout: &str, on: bool, toggle_act: Act) {
    let c = ui.c;
    let mut top = inner.cut_top(26.0);
    let tog = top.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(tog, on, &c, true);
    ui.spot(tog, title, 11.0, toggle_act).role = Role::Toggle(on);
    top.cut_right(8.0);
    if !readout.is_empty() {
        let rw = ui.p.measure(readout, 11.6, 700).ceil() + 6.0;
        ui.right(readout, top.cut_right(rw), 11.6, 700, if on { c.text } else { c.dim });
        top.cut_right(6.0);
    }
    if let Some(gl) = icon {
        ui.p.icon(gl, top.cut_left(18.0), 14.5, if on { c.text } else { c.dim });
        top.cut_left(7.0);
    }
    ui.text(&fit_line(ui, title, top.w, 13.2, 700), top, 13.2, 700, if on { c.text } else { c.dim });
}

#[allow(clippy::too_many_arguments)]
fn draw_dsp_toggle_slider_card(
    ui: &mut Ui,
    r: Rect,
    icon: Option<char>,
    title: &str,
    readout: &str,
    on: bool,
    toggle_act: Act,
    val_norm: f32,
    slide: Slide,
) {
    draw_fx_card_frame(ui, r);
    let mut inner = r.inset(13.0, 10.0);
    draw_fx_card_header(ui, &mut inner, icon, title, readout, on, toggle_act);
    inner.cut_top(8.0);
    ui.slider(inner.cut_top(26.0), val_norm, None, title, slide);
}

fn draw_compact_slider_row(ui: &mut Ui, a: &mut Rect, label: &str, readout: &str, val_norm: f32, slide: Slide) {
    let c = ui.c;
    let mut head = a.cut_top(18.0);
    let rw = ui.p.measure(readout, 11.2, 700).ceil() + 6.0;
    ui.right(readout, head.cut_right(rw), 11.2, 700, c.text);
    ui.text(&fit_line(ui, label, head.w, 11.6, 600), head, 11.6, 600, c.dim);
    a.cut_top(3.0);
    ui.slider(a.cut_top(24.0), val_norm, None, label, slide);
    a.cut_top(5.0);
}

fn draw_dynamics_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let d = &st.cfg.voice.dsp;
    let mut a = ui.p.area();

    // 1. Upgraded Noise Gate (Threshold + Hold + Release)
    let gate_card = a.cut_top(154.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, gate_card);
    let mut gi = gate_card.inset(13.0, 10.0);
    draw_fx_card_header(ui, &mut gi, None, tr("Noise Gate"), &format!("{:.0} dB", d.gate_threshold_db), d.gate_on, dsp_act(|s| s.gate_on ^= true));
    gi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut gi, tr("Threshold"), &format!("{:.0} dB", d.gate_threshold_db), norm(d.gate_threshold_db, -80.0, -10.0), Slide::VoiceGateThresh);
    // Compact side-by-side Hold & Release sliders
    let hr = gi.cut_top(46.0).columns(2, 10.0);
    let mut h_col = hr[0];
    draw_compact_slider_row(ui, &mut h_col, tr("Hold"), &format!("{:.0} ms", d.gate_hold_ms), norm(d.gate_hold_ms, 5.0, 400.0), Slide::VoiceGateHoldMs);
    let mut r_col = hr[1];
    draw_compact_slider_row(ui, &mut r_col, tr("Release"), &format!("{:.0} ms", d.gate_release_ms), norm(d.gate_release_ms, 20.0, 600.0), Slide::VoiceGateReleaseMs);

    // 2. Smart AI Noise Reduction (STFT Wiener + Strength)
    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(84.0),
        Some(g::SPARKLE_FX),
        tr("AI Noise Reduction"),
        &format!("{}%", (d.ai_noise_strength * 100.0).round() as i32),
        d.denoise_on,
        dsp_act(|s| s.denoise_on ^= true),
        d.ai_noise_strength.clamp(0.0, 1.0),
        Slide::VoiceAiNoiseStrength,
    );
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);

    // 3. De-Esser
    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(80.0),
        None,
        tr("De-Esser"),
        &format!("{}%", (d.deesser_amount * 100.0).round() as i32),
        d.deesser_on,
        dsp_act(|s| s.deesser_on ^= true),
        d.deesser_amount.clamp(0.0, 1.0),
        Slide::VoiceDeesser,
    );
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);

    // 4. Compressor (Threshold, Ratio, Auto makeup toggle, live GR bar)
    let comp_card = a.cut_top(242.0);
    draw_fx_card_frame(ui, comp_card);
    let mut ci = comp_card.inset(13.0, 10.0);
    let gr_db = if st.cfg.voice.enabled && d.compressor_on { st.voice.meters.gr_db.abs() } else { 0.0 };
    let gr_txt = if gr_db >= 0.2 { format!("-{gr_db:.1} dB") } else { String::new() };
    draw_fx_card_header(ui, &mut ci, None, tr("Compressor"), &gr_txt, d.compressor_on, dsp_act(|s| s.compressor_on ^= true));
    ci.cut_top(4.0);
    // Subtle live gain-reduction meter bar
    let gr_track = ci.cut_top(4.0);
    ui.p.fill(gr_track, 2.0, c.track);
    let gr_frac = (gr_db / 18.0).clamp(0.0, 1.0);
    if gr_frac > 0.01 {
        let gw = (gr_track.w * gr_frac).max(4.0);
        ui.p.fill(rect(gr_track.right() - gw, gr_track.y, gw, gr_track.h), 2.0, c.warn);
    }
    ci.cut_top(8.0);
    draw_compact_slider_row(ui, &mut ci, tr("Threshold"), &format!("{:.0} dB", d.compressor_threshold_db), norm(d.compressor_threshold_db, -40.0, 0.0), Slide::VoiceCompThresh);
    draw_compact_slider_row(ui, &mut ci, tr("Ratio"), &format!("{:.1}:1", d.compressor_ratio), norm(d.compressor_ratio, 1.0, 12.0), Slide::VoiceCompRatio);
    draw_compact_slider_row(ui, &mut ci, tr("Makeup"), &format!("+{:.1} dB", d.compressor_makeup_db), norm(d.compressor_makeup_db, 0.0, 18.0), Slide::VoiceCompMakeup);
    // Auto makeup compact toggle row
    let mut am_row = ci.cut_top(26.0);
    let am_tog = am_row.cut_right(38.0).center(36.0, 20.0);
    ui.p.toggle_switch(am_tog, d.comp_auto_makeup, &c, true);
    ui.spot(am_tog, tr("Auto makeup"), 10.0, Act::VoiceFxBool(FxField::CompAutoMakeup, !d.comp_auto_makeup)).role = Role::Toggle(d.comp_auto_makeup);
    ui.text(tr("Auto makeup"), am_row, 11.8, 600, if d.comp_auto_makeup { c.text } else { c.dim });
}

fn draw_tone_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let d = &st.cfg.voice.dsp;
    let mut a = ui.p.area();

    // 1. 3-Band EQ (promoted to top of EQ & Tone!)
    let eq_card = a.cut_top(196.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, eq_card);
    let mut ei = eq_card.inset(13.0, 10.0);
    draw_fx_card_header(ui, &mut ei, None, tr("3-Band EQ"), "", d.eq_on, dsp_act(|s| s.eq_on ^= true));
    ei.cut_top(6.0);
    draw_compact_slider_row(ui, &mut ei, tr("Low"), &format!("{:+.1} dB", d.eq_low_db), norm(d.eq_low_db, -12.0, 12.0), Slide::VoiceEqLow);
    draw_compact_slider_row(ui, &mut ei, tr("Mid"), &format!("{:+.1} dB", d.eq_mid_db), norm(d.eq_mid_db, -12.0, 12.0), Slide::VoiceEqMid);
    draw_compact_slider_row(ui, &mut ei, tr("High"), &format!("{:+.1} dB", d.eq_high_db), norm(d.eq_high_db, -12.0, 12.0), Slide::VoiceEqHigh);

    // 2. Voice Tone
    let vt_card = a.cut_top(146.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, vt_card);
    let mut vi = vt_card.inset(13.0, 10.0);
    draw_fx_card_header(ui, &mut vi, None, tr("Voice Tone"), "", d.voice_tone_on, dsp_act(|s| s.voice_tone_on ^= true));
    vi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut vi, tr("Warmth ↔ Bright"), &format!("{:+.1}", d.voice_tone_warmth), norm(d.voice_tone_warmth, -1.0, 1.0), Slide::VoiceToneWarmth);
    draw_compact_slider_row(ui, &mut vi, tr("Presence"), &format!("{}%", (d.voice_tone_presence * 100.0).round() as i32), d.voice_tone_presence.clamp(0.0, 1.0), Slide::VoiceTonePresence);

    // 3. Air Exciter
    let air_card = a.cut_top(196.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, air_card);
    let mut ai = air_card.inset(13.0, 10.0);
    draw_fx_card_header(ui, &mut ai, None, tr("Air Exciter"), "", d.air_exciter_on, dsp_act(|s| s.air_exciter_on ^= true));
    ai.cut_top(6.0);
    draw_compact_slider_row(ui, &mut ai, tr("Harmonics"), &format!("{}%", (d.air_exciter_harmonics * 100.0).round() as i32), d.air_exciter_harmonics.clamp(0.0, 1.0), Slide::VoiceAirHarmonics);
    draw_compact_slider_row(ui, &mut ai, tr("Range"), &format!("{:.1} kHz", d.air_exciter_range_khz), norm(d.air_exciter_range_khz, 2.0, 12.0), Slide::VoiceAirRangeKhz);
    draw_compact_slider_row(ui, &mut ai, tr("Mix"), &format!("{}%", (d.air_exciter_mix * 100.0).round() as i32), d.air_exciter_mix.clamp(0.0, 1.0), Slide::VoiceAirMix);

    // 4. Sub-Bass
    let sub_card = a.cut_top(196.0);
    draw_fx_card_frame(ui, sub_card);
    let mut si = sub_card.inset(13.0, 10.0);
    draw_fx_card_header(ui, &mut si, None, tr("Sub-Bass"), "", d.sub_bass_on, dsp_act(|s| s.sub_bass_on ^= true));
    si.cut_top(6.0);
    draw_compact_slider_row(ui, &mut si, tr("Depth"), &format!("{}%", (d.sub_bass_depth * 100.0).round() as i32), d.sub_bass_depth.clamp(0.0, 1.0), Slide::VoiceSubDepth);
    draw_compact_slider_row(ui, &mut si, tr("Freq"), &format!("{:.0} Hz", d.sub_bass_freq_hz), norm(d.sub_bass_freq_hz, 40.0, 160.0), Slide::VoiceSubFreqHz);
    draw_compact_slider_row(ui, &mut si, tr("Mix"), &format!("{}%", (d.sub_bass_mix * 100.0).round() as i32), d.sub_bass_mix.clamp(0.0, 1.0), Slide::VoiceSubMix);
    let _ = c;
}

/// Independent, chainable Fun FX cards (`Ear Destroyer`, `Autotune`, `Pitch`, `Robot`, `Megaphone`, `Cave Reverb`, `Ping-Pong`).
fn draw_effects_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let d = &st.cfg.voice.dsp;
    let fx = &d.fun_fx;
    let mut a = ui.p.area();

    // 1. Ear Destroyer (Intensity)
    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(88.0),
        Some(g::EAR_DESTROYER),
        tr("Ear Destroyer"),
        &format!("{}%", (fx.ear_destroyer_amt * 100.0).round() as i32),
        fx.ear_destroyer,
        Act::VoiceFxBool(FxField::EarDestroyer, !fx.ear_destroyer),
        fx.ear_destroyer_amt.clamp(0.0, 1.0),
        Slide::VoiceEarDestroyerAmt,
    );
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);

    // 2. Autotune (Speed + Key cycler C..B + Scale pills Chrom/Maj/Min)
    let auto_card = a.cut_top(160.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, auto_card);
    let mut ai = auto_card.inset(13.0, 10.0);
    draw_fx_card_header(
        ui,
        &mut ai,
        Some(g::AUTOTUNE),
        tr("Autotune"),
        &format!("{}%", (fx.autotune_speed * 100.0).round() as i32),
        fx.autotune,
        Act::VoiceFxBool(FxField::Autotune, !fx.autotune),
    );
    ai.cut_top(6.0);
    draw_compact_slider_row(ui, &mut ai, tr("Speed"), &format!("{}%", (fx.autotune_speed * 100.0).round() as i32), fx.autotune_speed.clamp(0.0, 1.0), Slide::VoiceAutotuneSpeed);
    ai.cut_top(2.0);

    // Key (`C..B` step pill) + Scale (`Chrom | Maj | Min`) compact single row
    let mut ks = ai.cut_top(28.0);
    let key_idx = (fx.autotune_key as usize) % 12;
    let next_key = ((key_idx + 1) % 12) as u8;
    let key_lbl = format!("{}: {}", tr("Key"), NOTE_NAMES[key_idx]);
    let kw = (ui.p.measure(&key_lbl, 11.4, 700).ceil() + 24.0).clamp(68.0, 126.0);
    let kr = ks.cut_left(kw);
    ui.p.fill(kr, 10.0, c.well);
    ui.p.stroke(kr, 10.0, 1.0, c.line);
    ui.center(&key_lbl, kr, 11.4, 700, c.text);
    ui.spot(kr, &key_lbl, 10.0, Act::VoiceFxU8(FxField::AutotuneKey, next_key));
    ks.cut_left(8.0);

    let sc_cells = ks.columns(3, 4.0);
    for (idx, (&lbl, cell)) in SCALE_LABELS.iter().zip(sc_cells).enumerate() {
        let on = fx.autotune_scale as usize == idx;
        ui.p.fill(cell, 9.0, if on { c.raised } else { c.well });
        ui.p.stroke(cell, 9.0, 1.0, if on { c.accent.alpha(0.55) } else { c.line });
        ui.center(lbl, cell.inset(2.0, 0.0), 11.0, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
        ui.spot(cell, lbl, 9.0, Act::VoiceFxU8(FxField::AutotuneScale, idx as u8)).role = Role::Radio(on);
    }

    // 3. Pitch (`Semitones` -40..+40)
    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(88.0),
        Some(g::PITCH_WAVE),
        tr("Pitch"),
        &format!("{:+.1} st", fx.pitch_semitones),
        fx.pitch_shift,
        Act::VoiceFxBool(FxField::PitchShift, !fx.pitch_shift),
        norm(fx.pitch_semitones, -40.0, 40.0),
        Slide::VoicePitch,
    );
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);

    // 4. Bitcrusher (`Intensity`)
    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(88.0),
        Some(g::SPARKLE_FX),
        tr("Bitcrusher"),
        &format!("{}%", (fx.bitcrush_amt * 100.0).round() as i32),
        fx.bitcrush,
        Act::VoiceFxBool(FxField::Bitcrush, !fx.bitcrush),
        fx.bitcrush_amt.clamp(0.0, 1.0),
        Slide::VoiceBitcrushAmt,
    );
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);

    // 5. Chopper (`Rate` Hz + `Depth`)
    let chop_card = a.cut_top(136.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, chop_card);
    let mut chi = chop_card.inset(13.0, 10.0);
    draw_fx_card_header(
        ui,
        &mut chi,
        Some(g::ZAP),
        tr("Chopper"),
        &format!("{:.1} Hz", fx.chopper_rate),
        fx.chopper,
        Act::VoiceFxBool(FxField::Chopper, !fx.chopper),
    );
    chi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut chi, tr("Rate"), &format!("{:.1} Hz", fx.chopper_rate), norm(fx.chopper_rate, 2.0, 32.0), Slide::VoiceChopperRate);
    draw_compact_slider_row(ui, &mut chi, tr("Depth"), &format!("{}%", (fx.chopper_depth * 100.0).round() as i32), fx.chopper_depth.clamp(0.0, 1.0), Slide::VoiceChopperDepth);

    // 6. Demon Choir (`Depth` + `Mix`)
    let cho_card = a.cut_top(136.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, cho_card);
    let mut choi = cho_card.inset(13.0, 10.0);
    draw_fx_card_header(
        ui,
        &mut choi,
        Some(g::FLAME),
        tr("Demon Choir"),
        &format!("{}%", (fx.chorus_mix * 100.0).round() as i32),
        fx.chorus,
        Act::VoiceFxBool(FxField::Chorus, !fx.chorus),
    );
    choi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut choi, tr("Depth"), &format!("{}%", (fx.chorus_depth * 100.0).round() as i32), fx.chorus_depth.clamp(0.0, 1.0), Slide::VoiceChorusDepth);
    draw_compact_slider_row(ui, &mut choi, tr("Mix"), &format!("{}%", (fx.chorus_mix * 100.0).round() as i32), fx.chorus_mix.clamp(0.0, 1.0), Slide::VoiceChorusMix);

    // 7. Jet Flanger (`Rate` Hz + `Depth`)
    let flg_card = a.cut_top(136.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, flg_card);
    let mut flgi = flg_card.inset(13.0, 10.0);
    draw_fx_card_header(
        ui,
        &mut flgi,
        Some(g::AIRPLANE),
        tr("Jet Flanger"),
        &format!("{:.1} Hz", fx.flanger_rate),
        fx.flanger,
        Act::VoiceFxBool(FxField::Flanger, !fx.flanger),
    );
    flgi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut flgi, tr("Rate"), &format!("{:.1} Hz", fx.flanger_rate), norm(fx.flanger_rate, 0.1, 8.0), Slide::VoiceFlangerRate);
    draw_compact_slider_row(ui, &mut flgi, tr("Depth"), &format!("{}%", (fx.flanger_depth * 100.0).round() as i32), fx.flanger_depth.clamp(0.0, 1.0), Slide::VoiceFlangerDepth);

    // 8. Alien Wah (`Rate` Hz + `Depth`)
    let wah_card = a.cut_top(136.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, wah_card);
    let mut wahi = wah_card.inset(13.0, 10.0);
    draw_fx_card_header(
        ui,
        &mut wahi,
        Some(g::ACTIVITY),
        tr("Alien Wah"),
        &format!("{:.1} Hz", fx.alien_rate),
        fx.alien_wah,
        Act::VoiceFxBool(FxField::AlienWah, !fx.alien_wah),
    );
    wahi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut wahi, tr("Rate"), &format!("{:.1} Hz", fx.alien_rate), norm(fx.alien_rate, 0.3, 12.0), Slide::VoiceAlienRate);
    draw_compact_slider_row(ui, &mut wahi, tr("Depth"), &format!("{}%", (fx.alien_depth * 100.0).round() as i32), fx.alien_depth.clamp(0.0, 1.0), Slide::VoiceAlienDepth);

    // 9. Robot (`Freq` Hz + `Mix`)
    let rob_card = a.cut_top(136.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, rob_card);
    let mut ri = rob_card.inset(13.0, 10.0);
    draw_fx_card_header(
        ui,
        &mut ri,
        Some(g::ROBOT_FX),
        tr("Robot"),
        &format!("{:.0} Hz", fx.robot_freq),
        fx.robot,
        Act::VoiceFxBool(FxField::Robot, !fx.robot),
    );
    ri.cut_top(6.0);
    draw_compact_slider_row(ui, &mut ri, tr("Freq"), &format!("{:.0} Hz", fx.robot_freq), norm(fx.robot_freq, 60.0, 400.0), Slide::VoiceRobotFreq);
    draw_compact_slider_row(ui, &mut ri, tr("Mix"), &format!("{}%", (fx.robot_mix * 100.0).round() as i32), fx.robot_mix.clamp(0.0, 1.0), Slide::VoiceRobotMix);

    // 5. Megaphone (`Intensity`)
    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(88.0),
        Some(g::MEGAPHONE),
        tr("Megaphone"),
        &format!("{}%", (fx.megaphone_drive * 100.0).round() as i32),
        fx.megaphone,
        Act::VoiceFxBool(FxField::Megaphone, !fx.megaphone),
        fx.megaphone_drive.clamp(0.0, 1.0),
        Slide::VoiceMegaphoneDrive,
    );
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);

    // 6. Cave Reverb (`Room` + `Mix`)
    let rev_card = a.cut_top(136.0);
    ui.section_break(a.y + 4.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, rev_card);
    let mut rvi = rev_card.inset(13.0, 10.0);
    draw_fx_card_header(
        ui,
        &mut rvi,
        Some(g::REVERB_WAVES),
        tr("Cave Reverb"),
        &format!("{}%", (fx.reverb_mix * 100.0).round() as i32),
        fx.reverb,
        Act::VoiceFxBool(FxField::Reverb, !fx.reverb),
    );
    rvi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut rvi, tr("Room"), &format!("{}%", (fx.reverb_size * 100.0).round() as i32), fx.reverb_size.clamp(0.0, 1.0), Slide::VoiceReverbSize);
    draw_compact_slider_row(ui, &mut rvi, tr("Mix"), &format!("{}%", (fx.reverb_mix * 100.0).round() as i32), fx.reverb_mix.clamp(0.0, 1.0), Slide::VoiceReverbMix);

    // 7. Ping-Pong (`Time`, `Feedback`, `Mix`)
    let pp_card = a.cut_top(188.0);
    draw_fx_card_frame(ui, pp_card);
    let mut pi = pp_card.inset(13.0, 10.0);
    draw_fx_card_header(ui, &mut pi, Some(g::EFFECTS_WAND), tr("Ping-Pong"), "", d.ping_pong_on, dsp_act(|s| s.ping_pong_on ^= true));
    pi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut pi, tr("Time"), &format!("{:.0} ms", d.ping_pong_time_ms), norm(d.ping_pong_time_ms, 60.0, 800.0), Slide::VoicePingTimeMs);
    draw_compact_slider_row(ui, &mut pi, tr("Feedback"), &format!("{}%", (d.ping_pong_feedback * 100.0).round() as i32), norm(d.ping_pong_feedback, 0.0, 0.92), Slide::VoicePingFeedback);
    draw_compact_slider_row(ui, &mut pi, tr("Mix"), &format!("{}%", (d.ping_pong_mix * 100.0).round() as i32), d.ping_pong_mix.clamp(0.0, 1.0), Slide::VoicePingMix);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_mixer_renders_all_tabs_cleanly_in_bounds() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let gfx = lumo_compose::Gfx::new().unwrap();
        let ctx = Ctx { apps: 6, monitor: 0, w: 1366.0, h: 768.0 };
        let mut st = State::new(Default::default(), look);
        st.cfg.voice.enabled = true;
        st.cfg.voice.ptt_enabled = true;
        st.voice_ptt_active = true;
        st.cfg.voice.dsp.tone_x = 0.35;
        st.cfg.voice.dsp.tone_y = 0.55;
        st.cfg.voice.dsp.fun_fx.autotune = true;
        st.panel_back.push(What::Call);
        let (w, h) = size(&st, ctx);
        assert!(w <= ctx.w && h <= ctx.h);

        for (page, slide, tab) in [
            (VoicePage::Mixer, VoiceMixerSlide::Input, VoiceTab::Dynamics),
            (VoicePage::Mixer, VoiceMixerSlide::Outputs, VoiceTab::Dynamics),
            (VoicePage::Fx, VoiceMixerSlide::Input, VoiceTab::Dynamics),
            (VoicePage::Fx, VoiceMixerSlide::Input, VoiceTab::Tone),
            (VoicePage::Fx, VoiceMixerSlide::Input, VoiceTab::Effects),
        ] {
            st.voice.page = page;
            st.voice.mixer_slide = slide;
            st.voice.section = tab;
            gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
                p.inner(rect(0.0, 0.0, w, h), |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    draw(&mut ui);
                    assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::PanelBack)));
                    assert!(ui.out.sprites.iter().any(|s| matches!(s.draw, Drawn::TabPill { .. })));
                    let (br, bh) = ui.out.body.expect("voice body");
                    if page == VoicePage::Fx && tab == VoiceTab::Tone {
                        assert!(bh >= 740.0, "Tone tab must expose full scroll height, got {bh}");
                    }
                    p.inner(rect(br.x, br.y, br.w, bh), |p| {
                        let mut bui = Ui::new(p, &st, ctx);
                        body(&mut bui);
                        if page == VoicePage::Mixer && slide == VoiceMixerSlide::Input {
                            let fader = bui.out.spots.iter().find(|s| matches!(s.act, Act::Slide(Slide::VoiceInputGainDb))).expect("vertical fader");
                            assert!(fader.r.h > fader.r.w * 1.35, "Mic Volume fader must be vertical");
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::Slide(Slide::VoiceTonePad))), "Tone XY pad spot");
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoicePttToggle)), "PTT toggle spot");
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoicePttCaptureStart)), "PTT capture spot");
                        }
                        if page == VoicePage::Fx && tab == VoiceTab::Effects {
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::EarDestroyer, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::Autotune, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::Bitcrush, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::Chopper, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::Chorus, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::Flanger, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::AlienWah, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::Robot, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::Megaphone, _))));
                            assert!(bui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceFxBool(FxField::Reverb, _))));
                        }
                    });
                })
            })
            .unwrap();
        }
    }
}
