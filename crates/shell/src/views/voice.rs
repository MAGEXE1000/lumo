//! Compact two-screen Coda / VoxMix Voice Mixer (`What::Voice`):
//! - Screen 1 (`VoicePage::Mixer`): Microphone channel (input picker, live In/Out dB meters,
//!   Gate & GR indicators, Mic Volume dB slider, Pan, Mute/Mono, A1/A2/B1/B2 bus routing),
//!   Outputs (`A1` Monitor + gain, `B1` Virtual Mic + install CTA if absent, `A2`, `B2`),
//!   and compact 1-App Audio Routing (`A1`/`B1` sends + App Mix Gain).
//! - Screen 2 (`VoicePage::Fx`): Full scrollable FX Rack with GPU-sliding `Dynamics`, `Tone`
//!   (Voice Tone, Air Exciter, Sub-Bass, 3-Band EQ), and `Effects` (Ping-Pong Delay, 7 Creative
//!   Voice FX, Effect Mix, Pitch) tabs.
use super::ai::fit_line;
use crate::state::*;
use crate::ui::*;
use lumo_compose::Align;
use lumo_core::color::Color;
use lumo_core::config::{VoiceDspSettings, VoiceFx};
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use std::rc::Rc;

const W: f32 = 436.0;
const H: f32 = 576.0;
const PAD: f32 = 16.0;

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
        VoiceTab::Effects => tr("Effects"),
    }
}

fn any_fx_active(d: &VoiceDspSettings) -> bool {
    d.gate_on
        || d.denoise_on
        || d.deesser_on
        || d.compressor_on
        || d.voice_tone_on
        || d.air_exciter_on
        || d.sub_bass_on
        || d.eq_on
        || d.ping_pong_on
        || d.fx != VoiceFx::Studio
        || d.pitch_semitones.abs() > 0.05
}

fn active_preset_name(st: &State) -> &str {
    st.cfg
        .voice
        .presets
        .iter()
        .find(|p| p.id == st.cfg.voice.active_preset)
        .map_or(tr("Custom"), |p| p.name.as_str())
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
    let fx_on = any_fx_active(&st.cfg.voice.dsp);

    // Header: optional `<` Back + Voice Mixer icon badge + title + `FX` pill + Power toggle.
    let mut head = a.cut_top(36.0);
    a.cut_top(10.0);

    if st.can_go_back() {
        let back = head.cut_left(32.0).center(30.0, 30.0);
        ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
        ui.p.icon(g::LEFT, back, 15.0, c.text);
        ui.spot(back, tr("Back"), 15.0, Act::PanelBack).tip = Some(tr("Back").into());
        head.cut_left(8.0);
    }

    let badge = head.cut_left(32.0).center(32.0, 32.0);
    let badge_col = if live_on { c.good } else { c.accent };
    ui.p.fill(badge, 10.0, badge_col.alpha(if c.dark { 0.20 } else { 0.14 }));
    ui.p.icon(g::VOICE_MIXER, badge, 17.5, badge_col);
    head.cut_left(10.0);

    // Right: Power switch + prominent `FX` pill button (with emerald dot when DSP/FX active).
    let pwr_r = head.cut_right(44.0).center(42.0, 24.0);
    ui.p.toggle_switch(pwr_r, live_on, &c, true);
    ui.spot(pwr_r, tr("Voice Mixer"), 12.0, Act::VoiceTogglePower).role = Role::Toggle(live_on);
    head.cut_right(8.0);

    let fx_lbl = tr("FX");
    let fx_w = (ui.p.measure(fx_lbl, 12.0, 800).ceil() + 30.0).max(56.0);
    let fx_r = head.cut_right(fx_w).center(fx_w, 28.0);
    let fx_bg = if fx_on {
        c.good.alpha(if c.dark { 0.18 } else { 0.13 })
    } else {
        c.card
    };
    ui.p.fill(fx_r, 14.0, fx_bg);
    ui.p.stroke(fx_r, 14.0, 1.0, if fx_on { c.good.alpha(0.55) } else { c.line });
    ui.p.circle(fx_r.x + 12.0, fx_r.cy(), 3.4, if fx_on { c.good } else { c.faint });
    ui.text(
        fx_lbl,
        rect(fx_r.x + 20.0, fx_r.y, (fx_r.w - 24.0).max(16.0), fx_r.h),
        12.0,
        800,
        if fx_on { c.text } else { c.dim },
    );
    ui.spot(fx_r, tr("Voice FX"), 14.0, Act::VoiceSetPage(VoicePage::Fx))
        .tip = Some(tr("Voice FX").into());
    head.cut_right(8.0);

    ui.enter_heading("voice:hdr:title", tr("Voice Mixer"), head, 17.5, 800, c.text, Align::Left);

    // Quick Preset Strip + optional inline Save Preset input.
    draw_preset_strip(ui, a);

    if let Some(err) = &st.voice.error {
        let eb = a.cut_top(28.0);
        a.cut_top(8.0);
        ui.p.fill(eb, 10.0, c.bad.alpha(if c.dark { 0.18 } else { 0.12 }));
        ui.text(&fit_line(ui, err, eb.w - 16.0, 11.4, 600), eb.inset(8.0, 0.0), 11.4, 600, c.bad);
    }
}

fn draw_fx_chrome(ui: &mut Ui, a: &mut Rect, c: lumo_core::color::Palette) {
    let st = ui.st;
    let live_on = st.cfg.voice.enabled;

    // Header: `<` Back (returns to Mixer) + bold "Voice FX" + active preset pill + Power toggle.
    let mut head = a.cut_top(36.0);
    a.cut_top(10.0);

    let back = head.cut_left(32.0).center(30.0, 30.0);
    ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
    ui.p.icon(g::LEFT, back, 15.0, c.text);
    ui.spot(back, tr("Back"), 15.0, Act::PanelBack).tip = Some(tr("Back").into());
    head.cut_left(10.0);

    let pwr_r = head.cut_right(44.0).center(42.0, 24.0);
    ui.p.toggle_switch(pwr_r, live_on, &c, true);
    ui.spot(pwr_r, tr("Voice Mixer"), 12.0, Act::VoiceTogglePower).role = Role::Toggle(live_on);
    head.cut_right(8.0);

    let pname = active_preset_name(st);
    let pw = (ui.p.measure(pname, 11.4, 700).ceil() + 22.0).clamp(52.0, 112.0);
    let pr = head.cut_right(pw).center(pw, 24.0);
    ui.p.fill(pr, 12.0, c.card);
    ui.p.stroke(pr, 12.0, 1.0, c.line);
    ui.center(&fit_line(ui, pname, pr.w - 10.0, 11.4, 700), pr.inset(5.0, 0.0), 11.4, 700, c.dim);
    head.cut_right(8.0);

    ui.enter_heading("voice:fx:title", tr("Voice FX"), head, 17.5, 800, c.text, Align::Left);

    // Smooth GPU sliding segmented tabs (`Dynamics` | `Tone` | `Effects` via `ui.tab_pill` + `ui.tab_spot`).
    let tabs: Vec<(String, bool, Act)> = VoiceTab::ALL
        .iter()
        .map(|&t| (tab_label(t).to_string(), st.voice.section == t, Act::VoiceSetTab(t)))
        .collect();
    ui.segments(a.cut_top(34.0), &tabs);
    a.cut_top(10.0);
}

fn draw_preset_strip(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut row = a.cut_top(28.0);
    a.cut_top(8.0);

    // Right `+` save preset button + subtle restore-defaults button when `< 4` presets exist.
    let plus_r = row.cut_right(28.0).center(26.0, 26.0);
    ui.p.circle(plus_r.cx(), plus_r.cy(), 13.0, if st.voice.creating_preset { c.accent } else { c.card });
    ui.p.icon(g::PLUS, plus_r, 13.5, if st.voice.creating_preset { c.on_accent } else { c.text });
    let act = if st.voice.creating_preset { Act::VoiceSavePresetCancel } else { Act::VoiceSavePresetStart };
    ui.spot(plus_r, tr("Save preset"), 13.0, act).tip = Some(tr("Save preset").into());
    row.cut_right(5.0);

    if st.cfg.voice.presets.len() < 4 {
        let rst_r = row.cut_right(28.0).center(26.0, 26.0);
        ui.p.circle(rst_r.cx(), rst_r.cy(), 13.0, c.card);
        ui.p.icon(g::UNDO, rst_r, 13.0, c.dim);
        ui.spot(rst_r, tr("Restore presets"), 13.0, Act::VoiceRestoreDefaultPresets)
            .tip = Some(tr("Restore presets").into());
        row.cut_right(5.0);
    }

    let can_delete = st.cfg.voice.presets.len() > 1;
    let mut x = row.x;
    for preset in &st.cfg.voice.presets {
        let rem = row.right() - x;
        if rem < 48.0 {
            break;
        }
        let on = st.cfg.voice.active_preset == preset.id;
        let del_extra = if can_delete { 18.0 } else { 0.0 };
        let short_name = if st.cfg.voice.presets.len() >= 4 && !preset.custom {
            preset.name.split_whitespace().next().unwrap_or(&preset.name)
        } else {
            preset.name.as_str()
        };
        let w = (ui.p.measure(short_name, 11.2, 700).ceil() + 20.0 + del_extra).min(rem).min(118.0);
        let pill = rect(x, row.y + 1.0, w, 26.0);
        ui.p.fill(pill, 13.0, if on { c.accent } else { c.card });
        // Primary select spot FIRST, subtle `×` delete spot SECOND (`.rposition` rule!).
        ui.spot(pill, &preset.name, 13.0, Act::VoiceSelectPreset(preset.id.clone())).role = Role::Radio(on);

        if can_delete {
            let text_r = rect(pill.x + 9.0, pill.y, (pill.w - 27.0).max(16.0), pill.h);
            let fitted = fit_line(ui, short_name, text_r.w, 11.2, if on { 700 } else { 600 });
            ui.text(&fitted, text_r, 11.2, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
            let xr = rect(pill.right() - 20.0, pill.cy() - 8.0, 16.0, 16.0);
            ui.p.icon(g::CLOSE, xr, 10.0, if on { c.on_accent.alpha(0.82) } else { c.dim.alpha(0.85) });
            ui.spot(xr, tr("Delete"), 8.0, Act::VoiceDeletePreset(preset.id.clone())).tip = Some(tr("Delete").into());
        } else {
            let text_r = pill.inset(8.0, 0.0);
            let fitted = fit_line(ui, short_name, text_r.w, 11.2, if on { 700 } else { 600 });
            ui.center(&fitted, text_r, 11.2, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
        }
        x += w + 5.0;
    }

    if st.voice.creating_preset {
        let mut form = a.cut_top(34.0);
        a.cut_top(8.0);
        let save_w = (ui.p.measure(tr("Save"), 12.0, 700).ceil() + 26.0).max(62.0);
        let sb = form.cut_right(save_w).center(save_w, 30.0);
        ui.p.fill(sb, 15.0, c.accent);
        ui.center(tr("Save"), sb, 12.0, 700, c.on_accent);
        ui.spot(sb, tr("Save"), 15.0, Act::VoiceSavePresetSubmit);
        form.cut_right(6.0);
        ui.field(form, Field::VoicePresetName, tr("Preset name"), None, 12.5);
    }
}

fn mixer_body_height(st: &State) -> f32 {
    let has_virtual = st.voice.devices.iter().any(|d| !d.is_input && d.is_virtual);
    let mic_card_h = 278.0;
    let out_card_h = 28.0
        + 4.0 * 38.0
        + if st.cfg.voice.send_a1 { 48.0 } else { 0.0 }
        + if !has_virtual { 36.0 } else { 0.0 }
        + 14.0;
    let app_rows = st.voice.routable_apps.len().min(4);
    let app_card_h = 30.0 + 30.0 + app_rows as f32 * 32.0 + 50.0 + 16.0;
    mic_card_h + 10.0 + out_card_h + 10.0 + app_card_h + 12.0
}

fn body_height(st: &State) -> f32 {
    match st.voice.page {
        VoicePage::Mixer => mixer_body_height(st),
        VoicePage::Fx => match st.voice.section {
            VoiceTab::Dynamics => 3.0 * 80.0 + 196.0 + 3.0 * 8.0 + 14.0,
            VoiceTab::Tone => 146.0 + 3.0 * 196.0 + 3.0 * 8.0 + 14.0,
            VoiceTab::Effects => 196.0 + 116.0 + 128.0 + 2.0 * 8.0 + 14.0,
        },
    }
}

pub fn body(ui: &mut Ui) {
    match ui.st.voice.page {
        VoicePage::Mixer => draw_mixer_body(ui),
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

fn draw_mixer_body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let v = &st.cfg.voice;
    let m = &st.voice.meters;
    let active = v.enabled;

    let inputs: Vec<_> = st.voice.devices.iter().filter(|d| d.is_input).collect();
    let outputs: Vec<_> = st.voice.devices.iter().filter(|d| !d.is_input).collect();
    let hw_outputs: Vec<_> = outputs.iter().copied().filter(|d| !d.is_virtual).collect();
    let has_virtual = outputs.iter().any(|d| d.is_virtual);

    // -----------------------------------------------------------------------
    // Card 1: Microphone Channel Card
    // -----------------------------------------------------------------------
    let mic_card = a.cut_top(278.0);
    a.cut_top(10.0);
    ui.card(mic_card);
    let mut mc = mic_card.inset(13.0, 10.0);

    // Header row: MICROPHONE + Refresh devices button.
    let mut mh = mc.cut_top(22.0);
    let ref_r = mh.cut_right(24.0).center(22.0, 22.0);
    ui.p.circle(ref_r.cx(), ref_r.cy(), 11.0, c.well);
    ui.p.icon(g::REFRESH, ref_r, 12.0, c.dim);
    ui.spot(ref_r, tr("Refresh"), 11.0, Act::VoiceRefreshDevices).tip = Some(tr("Refresh").into());
    ui.text(tr("Microphone"), mh, 12.2, 700, c.dim);
    mc.cut_top(5.0);

    // Input device selector pill (cycles capture devices on click).
    let in_row = mc.cut_top(34.0);
    mc.cut_top(8.0);
    ui.p.fill(in_row, 11.0, c.well);
    ui.p.stroke(in_row, 11.0, 1.0, c.line);
    let (in_name, _) = resolved_device_name(&inputs, &v.input_device, false, false);
    let next_in = next_device_id(&inputs, &v.input_device, false);
    if !next_in.is_empty() {
        ui.spot(in_row, &in_name, 11.0, Act::VoiceSelectInput(next_in))
            .tip = Some(in_name.clone());
    }
    let mut ir = in_row.inset(10.0, 0.0);
    ui.p.icon(if v.mic_mute { g::MIC_OFF } else { g::MIC }, ir.cut_left(18.0), 14.5, if v.mic_mute { c.bad } else { c.accent });
    ir.cut_left(7.0);
    if inputs.len() > 1 {
        ui.p.icon(g::DOWN, ir.cut_right(14.0), 12.0, c.dim);
        ir.cut_right(4.0);
    }
    ui.text(&fit_line(ui, &in_name, ir.w, 12.4, 600), ir, 12.4, 600, c.text);

    // Compact Live `In` / `Out` dB Meters + `Gate` dot + `GR` readout.
    draw_inline_meters(ui, mc.cut_top(34.0));
    mc.cut_top(8.0);

    // Mic Volume slider (`-24..+18 dB`).
    draw_compact_slider_row(
        ui,
        &mut mc,
        tr("Mic Volume"),
        &format!("{:+.1} dB", v.input_gain_db),
        norm(v.input_gain_db, -24.0, 18.0),
        Slide::VoiceInputGainDb,
    );

    // Pan slider + Mute / Mono compact toggle pills on one crisp row.
    let mut ctrl_row = mc.cut_top(30.0);
    mc.cut_top(8.0);
    let mono_lbl = tr("Mono");
    let mono_w = (ui.p.measure(mono_lbl, 11.2, 700).ceil() + 20.0).max(54.0);
    let mono_r = ctrl_row.cut_right(mono_w).center(mono_w, 26.0);
    ui.p.fill(mono_r, 13.0, if v.mic_mono { c.accent } else { c.well });
    ui.center(mono_lbl, mono_r, 11.2, 700, if v.mic_mono { c.on_accent } else { c.dim });
    ui.spot(mono_r, mono_lbl, 13.0, Act::VoiceToggleMicMono).role = Role::Toggle(v.mic_mono);
    ctrl_row.cut_right(6.0);

    let mute_lbl = tr("Mute");
    let mute_w = (ui.p.measure(mute_lbl, 11.2, 700).ceil() + 20.0).max(54.0);
    let mute_r = ctrl_row.cut_right(mute_w).center(mute_w, 26.0);
    ui.p.fill(mute_r, 13.0, if v.mic_mute { c.bad } else { c.well });
    ui.center(mute_lbl, mute_r, 11.2, 700, if v.mic_mute { ink_on(c.bad) } else { c.dim });
    ui.spot(mute_r, mute_lbl, 13.0, Act::VoiceToggleMicMute).role = Role::Toggle(v.mic_mute);
    ctrl_row.cut_right(10.0);

    let pan_txt = if v.mic_pan.abs() < 0.04 {
        "C".to_string()
    } else if v.mic_pan < 0.0 {
        format!("L{}", (v.mic_pan.abs() * 100.0).round() as i32)
    } else {
        format!("R{}", (v.mic_pan * 100.0).round() as i32)
    };
    let pw = (ui.p.measure(&pan_txt, 10.8, 700).ceil() + 6.0).max(26.0);
    ui.right(&pan_txt, ctrl_row.cut_right(pw), 10.8, 700, c.dim);
    ctrl_row.cut_right(4.0);
    let pan_lbl_w = ui.p.measure(tr("Pan"), 11.0, 600).ceil() + 6.0;
    ui.text(tr("Pan"), ctrl_row.cut_left(pan_lbl_w), 11.0, 600, c.dim);
    ui.slider(ctrl_row.center(ctrl_row.w, 20.0), norm(v.mic_pan, -1.0, 1.0), None, tr("Pan"), Slide::VoiceMicPan);

    // 2×2 Bus Send Toggle Pills (`A1 Monitor` | `B1 Virtual`, `A2` | `B2`).
    let buses: [(u8, &str, &str, bool, bool); 4] = [
        (0, "A1", tr("Monitor"), v.send_a1, active && m.bus_active[0]),
        (2, "B1", tr("Virtual Mic"), v.send_b1, active && m.bus_active[2]),
        (1, "A2", tr("Output 2"), v.send_a2, active && m.bus_active[1]),
        (3, "B2", tr("Virtual 2"), v.send_b2, active && m.bus_active[3]),
    ];
    let b_row1 = mc.cut_top(28.0);
    mc.cut_top(6.0);
    let b_row2 = mc.cut_top(28.0);
    for (slice, row_r) in [(&buses[..2], b_row1), (&buses[2..], b_row2)] {
        for (&(bus_idx, tag, label, on, live_bus), cell) in slice.iter().zip(row_r.columns(2, 6.0)) {
            let bg = if on {
                if c.dark { Color::WHITE } else { c.accent }
            } else {
                c.well
            };
            let fg = if on {
                if c.dark { lumo_core::color::rgb(0x0d0d10) } else { c.on_accent }
            } else {
                c.dim
            };
            ui.p.fill(cell, 11.0, bg);
            let mut ci = cell.inset(10.0, 0.0);
            let dot_col = if live_bus {
                c.good
            } else if on {
                fg.alpha(0.45)
            } else {
                c.faint.alpha(0.45)
            };
            ui.p.circle(ci.x + 4.0, ci.cy(), 3.2, dot_col);
            ci.cut_left(12.0);
            let tw = ui.p.measure(tag, 10.8, 800).ceil() + 6.0;
            ui.text(tag, ci.cut_left(tw), 10.8, 800, if on { fg } else { c.text });
            ui.text(&fit_line(ui, label, ci.w, 11.2, if on { 700 } else { 500 }), ci, 11.2, if on { 700 } else { 500 }, fg);
            ui.spot(cell, &format!("{tag} {label}"), 11.0, Act::VoiceToggleBus(bus_idx)).role = Role::Toggle(on);
        }
    }

    // -----------------------------------------------------------------------
    // Card 2: Compact Outputs Card (`A1`, `B1`, `A2`, `B2`)
    // -----------------------------------------------------------------------
    let out_card_h = 28.0
        + 4.0 * 38.0
        + if v.send_a1 { 48.0 } else { 0.0 }
        + if !has_virtual { 36.0 } else { 0.0 }
        + 14.0;
    let out_card = a.cut_top(out_card_h);
    a.cut_top(10.0);
    ui.card(out_card);
    let mut oc = out_card.inset(13.0, 10.0);
    ui.text(tr("Outputs"), oc.cut_top(20.0), 12.2, 700, c.dim);
    oc.cut_top(4.0);

    // A1 — Hardware Monitor Output 1
    let a1_pool = if hw_outputs.is_empty() { &outputs } else { &hw_outputs };
    let (a1_name, _) = resolved_device_name(a1_pool, &v.out_a1_device, false, false);
    let next_a1 = next_device_id(a1_pool, &v.out_a1_device, false);
    draw_output_bus_row(
        ui,
        oc.cut_top(38.0),
        "A1",
        &a1_name,
        v.send_a1,
        active && m.bus_active[0],
        false,
        Act::VoiceSelectOutput { bus: 0, id: next_a1 },
    );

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

    // B1 — Virtual Mic Render Output 1
    let (b1_name, b1_virt) = resolved_device_name(&outputs, &v.out_b1_device, true, false);
    let next_b1 = next_device_id(&outputs, &v.out_b1_device, false);
    draw_output_bus_row(
        ui,
        oc.cut_top(38.0),
        "B1",
        &b1_name,
        v.send_b1,
        active && m.bus_active[2],
        b1_virt,
        Act::VoiceSelectOutput { bus: 2, id: next_b1 },
    );

    if !has_virtual {
        oc.cut_top(4.0);
        let btn = oc.cut_top(30.0);
        ui.p.fill(btn, 15.0, c.accent.alpha(if c.dark { 0.20 } else { 0.14 }));
        ui.center(tr("Install virtual cable"), btn, 11.8, 700, c.accent);
        ui.spot(btn, tr("Install virtual cable"), 15.0, Act::VoiceInstallVirtualCable);
    }

    // A2 — Secondary Hardware Output
    let (a2_name, _) = resolved_device_name(a1_pool, &v.out_a2_device, false, true);
    let next_a2 = next_device_id(a1_pool, &v.out_a2_device, true);
    draw_output_bus_row(
        ui,
        oc.cut_top(38.0),
        "A2",
        &a2_name,
        v.send_a2,
        active && m.bus_active[1],
        false,
        Act::VoiceSelectOutput { bus: 1, id: next_a2 },
    );

    // B2 — Secondary Virtual Output
    let (b2_name, b2_virt) = resolved_device_name(&outputs, &v.out_b2_device, true, true);
    let next_b2 = next_device_id(&outputs, &v.out_b2_device, true);
    draw_output_bus_row(
        ui,
        oc.cut_top(38.0),
        "B2",
        &b2_name,
        v.send_b2,
        active && m.bus_active[3],
        b2_virt,
        Act::VoiceSelectOutput { bus: 3, id: next_b2 },
    );

    // -----------------------------------------------------------------------
    // Card 3: Compact 1-App Audio Routing Card
    // -----------------------------------------------------------------------
    let app_rows = st.voice.routable_apps.len().min(4);
    let app_card_h = 30.0 + 30.0 + app_rows as f32 * 32.0 + 50.0 + 16.0;
    let app_card = a.cut_top(app_card_h);
    ui.card(app_card);
    let mut ac = app_card.inset(13.0, 10.0);

    // Header: App Audio + A1 / B1 bus send toggles for routed app.
    let mut ah = ac.cut_top(24.0);
    let b1_app_r = ah.cut_right(36.0).center(34.0, 22.0);
    ui.p.fill(b1_app_r, 11.0, if v.app_send_b1 { c.accent } else { c.well });
    ui.center("B1", b1_app_r, 10.8, 800, if v.app_send_b1 { c.on_accent } else { c.dim });
    ui.spot(b1_app_r, "B1", 11.0, Act::VoiceToggleAppBus(1)).role = Role::Toggle(v.app_send_b1);
    ah.cut_right(5.0);

    let a1_app_r = ah.cut_right(36.0).center(34.0, 22.0);
    ui.p.fill(a1_app_r, 11.0, if v.app_send_a1 { c.accent } else { c.well });
    ui.center("A1", a1_app_r, 10.8, 800, if v.app_send_a1 { c.on_accent } else { c.dim });
    ui.spot(a1_app_r, "A1", 11.0, Act::VoiceToggleAppBus(0)).role = Role::Toggle(v.app_send_a1);
    ah.cut_right(8.0);
    ui.text(tr("App Audio"), ah, 12.2, 700, c.dim);
    ac.cut_top(4.0);

    // `Off (mic only)` row + running audio apps.
    let off_row = ac.cut_top(28.0);
    let off_on = v.routed_app.is_none();
    if off_on {
        ui.p.fill(off_row, 9.0, c.accent.alpha(if c.dark { 0.16 } else { 0.12 }));
    }
    ui.spot(off_row, tr("Off (mic only)"), 9.0, Act::VoiceSelectRoutedApp(None)).role = Role::Radio(off_on);
    ui.text(
        tr("Off (mic only)"),
        off_row.inset(8.0, 0.0),
        11.8,
        if off_on { 700 } else { 500 },
        if off_on { c.accent } else { c.dim },
    );

    for app in st.voice.routable_apps.iter().take(4) {
        let row = ac.cut_top(32.0);
        let on = v.routed_app.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(&app.exe));
        if on {
            ui.p.fill(row.inset(0.0, 2.0), 9.0, c.accent.alpha(if c.dark { 0.18 } else { 0.12 }));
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
}

fn draw_inline_meters(ui: &Ui, mut r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let m = &st.voice.meters;
    let active = st.cfg.voice.enabled;

    let gr_txt = if active && m.gr_db < -0.2 {
        format!("GR {:.1}", m.gr_db)
    } else {
        "GR 0.0".to_string()
    };
    let gw = (ui.p.measure(&gr_txt, 10.6, 700).ceil() + 12.0).max(54.0);
    let mut right = r.cut_right(gw);
    let gate_row = right.cut_top(15.0);
    let gate_on = active && m.gate_open;
    ui.p.circle(gate_row.x + 4.5, gate_row.cy(), 3.0, if gate_on { c.good } else { c.faint });
    ui.text(tr("Gate"), rect(gate_row.x + 11.0, gate_row.y, gate_row.w - 11.0, gate_row.h), 10.4, 700, if gate_on { c.good } else { c.dim });
    right.cut_top(2.0);
    ui.text(&gr_txt, right, 10.4, 700, if active && m.gr_db < -1.0 { c.warn } else { c.dim });
    r.cut_right(10.0);

    let in_frac = if active { db_to_frac(m.in_db) } else { 0.0 };
    let out_frac = if active { db_to_frac(m.out_db) } else { 0.0 };
    for (idx, (lbl, frac, col)) in [(tr("In"), in_frac, c.accent), (tr("Out"), out_frac, c.good)]
        .into_iter()
        .enumerate()
    {
        let mut row = r.cut_top(15.0);
        if idx == 0 {
            r.cut_top(4.0);
        }
        ui.text(lbl, row.cut_left(26.0), 10.6, 700, c.dim);
        let track = rect(row.x, row.cy() - 3.0, row.w, 6.0);
        ui.p.fill(track, 3.0, c.track);
        let fw = (track.w * frac).clamp(0.0, track.w);
        if fw > 1.5 {
            let meter_col = if frac > 0.90 { c.bad } else if frac > 0.78 { c.warn } else { col };
            ui.p.fill(rect(track.x, track.y, fw.max(6.0), track.h), 3.0, meter_col);
        }
    }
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
    ui.p.fill(
        tag_r,
        7.0,
        if bus_on {
            c.accent.alpha(if c.dark { 0.22 } else { 0.14 })
        } else {
            c.well
        },
    );
    ui.center(tag, tag_r, 10.8, 800, if bus_on { c.accent } else { c.dim });
    row.cut_left(8.0);

    ui.p.fill(row, 10.0, c.well);
    ui.p.stroke(row, 10.0, 1.0, if live { c.good.alpha(0.45) } else { c.line });
    ui.spot(row, &format!("{tag}: {name}"), 10.0, act).tip = Some(name.to_string());

    let mut ir = row.inset(9.0, 0.0);
    ui.p.icon(g::DOWN, ir.cut_right(14.0), 11.5, c.dim);
    ir.cut_right(4.0);
    if is_virtual {
        let vw = ui.p.measure(tr("Virtual"), 9.8, 700).ceil() + 12.0;
        let vp = ir.cut_right(vw).center(vw, 18.0);
        ui.p.fill(vp, 9.0, c.good.alpha(if c.dark { 0.20 } else { 0.14 }));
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

fn draw_fx_card_frame(ui: &Ui, r: Rect, active: bool) {
    let c = ui.c;
    ui.card(r);
    if active {
        ui.p.stroke(r, c.card_radius, 1.2, c.good.alpha(if c.dark { 0.60 } else { 0.50 }));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_dsp_toggle_slider_card(
    ui: &mut Ui,
    r: Rect,
    title: &str,
    readout: &str,
    on: bool,
    toggle_act: Act,
    val_norm: f32,
    slide: Slide,
) {
    let c = ui.c;
    draw_fx_card_frame(ui, r, on);
    let mut inner = r.inset(13.0, 10.0);
    let mut top = inner.cut_top(26.0);
    let tog = top.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(tog, on, &c, true);
    ui.spot(tog, title, 11.0, toggle_act).role = Role::Toggle(on);
    top.cut_right(8.0);
    let rw = ui.p.measure(readout, 11.8, 700).ceil() + 6.0;
    ui.right(readout, top.cut_right(rw), 11.8, 700, if on { c.good } else { c.dim });
    top.cut_right(6.0);
    ui.text(title, top, 13.4, 700, if on { c.text } else { c.dim });

    inner.cut_top(8.0);
    ui.slider(inner.cut_top(26.0), val_norm, None, title, slide);
}

fn draw_compact_slider_row(ui: &mut Ui, a: &mut Rect, label: &str, readout: &str, val_norm: f32, slide: Slide) {
    let c = ui.c;
    let mut head = a.cut_top(18.0);
    let rw = ui.p.measure(readout, 11.2, 700).ceil() + 6.0;
    ui.right(readout, head.cut_right(rw), 11.2, 700, c.text);
    ui.text(label, head, 11.6, 600, c.dim);
    a.cut_top(3.0);
    ui.slider(a.cut_top(24.0), val_norm, None, label, slide);
    a.cut_top(5.0);
}

fn draw_dynamics_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let d = &st.cfg.voice.dsp;
    let mut a = ui.p.area();

    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(80.0),
        tr("Noise Gate"),
        &format!("{:.0} dB", d.gate_threshold_db),
        d.gate_on,
        dsp_act(|s| s.gate_on ^= true),
        norm(d.gate_threshold_db, -80.0, -10.0),
        Slide::VoiceGateThresh,
    );
    a.cut_top(8.0);

    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(80.0),
        tr("AI Noise Reduction"),
        &format!("{}%", (d.denoise_strength * 100.0).round() as i32),
        d.denoise_on,
        dsp_act(|s| s.denoise_on ^= true),
        d.denoise_strength.clamp(0.0, 1.0),
        Slide::VoiceDenoise,
    );
    a.cut_top(8.0);

    draw_dsp_toggle_slider_card(
        ui,
        a.cut_top(80.0),
        tr("De-Esser"),
        &format!("{}%", (d.deesser_amount * 100.0).round() as i32),
        d.deesser_on,
        dsp_act(|s| s.deesser_on ^= true),
        d.deesser_amount.clamp(0.0, 1.0),
        Slide::VoiceDeesser,
    );
    a.cut_top(8.0);

    // Compressor card.
    let comp_card = a.cut_top(196.0);
    draw_fx_card_frame(ui, comp_card, d.compressor_on);
    let mut ci = comp_card.inset(13.0, 10.0);
    let mut ch = ci.cut_top(26.0);
    let ctog = ch.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(ctog, d.compressor_on, &c, true);
    ui.spot(ctog, tr("Compressor"), 11.0, dsp_act(|s| s.compressor_on ^= true)).role = Role::Toggle(d.compressor_on);
    ui.text(tr("Compressor"), ch, 13.4, 700, if d.compressor_on { c.text } else { c.dim });
    ci.cut_top(6.0);
    draw_compact_slider_row(ui, &mut ci, tr("Threshold"), &format!("{:.0} dB", d.compressor_threshold_db), norm(d.compressor_threshold_db, -40.0, 0.0), Slide::VoiceCompThresh);
    draw_compact_slider_row(ui, &mut ci, tr("Ratio"), &format!("{:.1}:1", d.compressor_ratio), norm(d.compressor_ratio, 1.0, 12.0), Slide::VoiceCompRatio);
    draw_compact_slider_row(ui, &mut ci, tr("Makeup"), &format!("+{:.1} dB", d.compressor_makeup_db), norm(d.compressor_makeup_db, 0.0, 18.0), Slide::VoiceCompMakeup);
}

fn draw_tone_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let d = &st.cfg.voice.dsp;
    let mut a = ui.p.area();

    // 1. Voice Tone card (Warmth ↔ Bright + Presence).
    let vt_card = a.cut_top(146.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, vt_card, d.voice_tone_on);
    let mut vi = vt_card.inset(13.0, 10.0);
    let mut vh = vi.cut_top(26.0);
    let vtog = vh.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(vtog, d.voice_tone_on, &c, true);
    ui.spot(vtog, tr("Voice Tone"), 11.0, dsp_act(|s| s.voice_tone_on ^= true)).role = Role::Toggle(d.voice_tone_on);
    ui.text(tr("Voice Tone"), vh, 13.4, 700, if d.voice_tone_on { c.text } else { c.dim });
    vi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut vi, tr("Warmth ↔ Bright"), &format!("{:+.1}", d.voice_tone_warmth), norm(d.voice_tone_warmth, -1.0, 1.0), Slide::VoiceToneWarmth);
    draw_compact_slider_row(ui, &mut vi, tr("Presence"), &format!("{}%", (d.voice_tone_presence * 100.0).round() as i32), d.voice_tone_presence.clamp(0.0, 1.0), Slide::VoiceTonePresence);

    // 2. Air Exciter card (Harmonics + Range kHz + Mix).
    let air_card = a.cut_top(196.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, air_card, d.air_exciter_on);
    let mut ai = air_card.inset(13.0, 10.0);
    let mut ah = ai.cut_top(26.0);
    let atog = ah.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(atog, d.air_exciter_on, &c, true);
    ui.spot(atog, tr("Air Exciter"), 11.0, dsp_act(|s| s.air_exciter_on ^= true)).role = Role::Toggle(d.air_exciter_on);
    ui.text(tr("Air Exciter"), ah, 13.4, 700, if d.air_exciter_on { c.text } else { c.dim });
    ai.cut_top(6.0);
    draw_compact_slider_row(ui, &mut ai, tr("Harmonics"), &format!("{}%", (d.air_exciter_harmonics * 100.0).round() as i32), d.air_exciter_harmonics.clamp(0.0, 1.0), Slide::VoiceAirHarmonics);
    draw_compact_slider_row(ui, &mut ai, tr("Range"), &format!("{:.1} kHz", d.air_exciter_range_khz), norm(d.air_exciter_range_khz, 2.0, 12.0), Slide::VoiceAirRangeKhz);
    draw_compact_slider_row(ui, &mut ai, tr("Mix"), &format!("{}%", (d.air_exciter_mix * 100.0).round() as i32), d.air_exciter_mix.clamp(0.0, 1.0), Slide::VoiceAirMix);

    // 3. Sub-Bass card (Depth + Freq Hz + Mix).
    let sub_card = a.cut_top(196.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, sub_card, d.sub_bass_on);
    let mut si = sub_card.inset(13.0, 10.0);
    let mut sh = si.cut_top(26.0);
    let stog = sh.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(stog, d.sub_bass_on, &c, true);
    ui.spot(stog, tr("Sub-Bass"), 11.0, dsp_act(|s| s.sub_bass_on ^= true)).role = Role::Toggle(d.sub_bass_on);
    ui.text(tr("Sub-Bass"), sh, 13.4, 700, if d.sub_bass_on { c.text } else { c.dim });
    si.cut_top(6.0);
    draw_compact_slider_row(ui, &mut si, tr("Depth"), &format!("{}%", (d.sub_bass_depth * 100.0).round() as i32), d.sub_bass_depth.clamp(0.0, 1.0), Slide::VoiceSubDepth);
    draw_compact_slider_row(ui, &mut si, tr("Freq"), &format!("{:.0} Hz", d.sub_bass_freq_hz), norm(d.sub_bass_freq_hz, 40.0, 160.0), Slide::VoiceSubFreqHz);
    draw_compact_slider_row(ui, &mut si, tr("Mix"), &format!("{}%", (d.sub_bass_mix * 100.0).round() as i32), d.sub_bass_mix.clamp(0.0, 1.0), Slide::VoiceSubMix);

    // 4. 3-Band EQ card (Low + Mid + High).
    let eq_card = a.cut_top(196.0);
    draw_fx_card_frame(ui, eq_card, d.eq_on);
    let mut ei = eq_card.inset(13.0, 10.0);
    let mut eh = ei.cut_top(26.0);
    let etog = eh.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(etog, d.eq_on, &c, true);
    ui.spot(etog, tr("3-Band EQ"), 11.0, dsp_act(|s| s.eq_on ^= true)).role = Role::Toggle(d.eq_on);
    ui.text(tr("3-Band EQ"), eh, 13.4, 700, if d.eq_on { c.text } else { c.dim });
    ei.cut_top(6.0);
    draw_compact_slider_row(ui, &mut ei, tr("Low"), &format!("{:+.1} dB", d.eq_low_db), norm(d.eq_low_db, -12.0, 12.0), Slide::VoiceEqLow);
    draw_compact_slider_row(ui, &mut ei, tr("Mid"), &format!("{:+.1} dB", d.eq_mid_db), norm(d.eq_mid_db, -12.0, 12.0), Slide::VoiceEqMid);
    draw_compact_slider_row(ui, &mut ei, tr("High"), &format!("{:+.1} dB", d.eq_high_db), norm(d.eq_high_db, -12.0, 12.0), Slide::VoiceEqHigh);
}

fn draw_effects_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let d = &st.cfg.voice.dsp;
    let mut a = ui.p.area();

    // 1. Ping-Pong Stereo Delay card (Time ms + Feedback + Mix).
    let pp_card = a.cut_top(196.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, pp_card, d.ping_pong_on);
    let mut pi = pp_card.inset(13.0, 10.0);
    let mut ph = pi.cut_top(26.0);
    let ptog = ph.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(ptog, d.ping_pong_on, &c, true);
    ui.spot(ptog, tr("Ping-Pong"), 11.0, dsp_act(|s| s.ping_pong_on ^= true)).role = Role::Toggle(d.ping_pong_on);
    ui.text(tr("Ping-Pong"), ph, 13.4, 700, if d.ping_pong_on { c.text } else { c.dim });
    pi.cut_top(6.0);
    draw_compact_slider_row(ui, &mut pi, tr("Time"), &format!("{:.0} ms", d.ping_pong_time_ms), norm(d.ping_pong_time_ms, 60.0, 800.0), Slide::VoicePingTimeMs);
    draw_compact_slider_row(ui, &mut pi, tr("Feedback"), &format!("{}%", (d.ping_pong_feedback * 100.0).round() as i32), norm(d.ping_pong_feedback, 0.0, 0.85), Slide::VoicePingFeedback);
    draw_compact_slider_row(ui, &mut pi, tr("Mix"), &format!("{}%", (d.ping_pong_mix * 100.0).round() as i32), d.ping_pong_mix.clamp(0.0, 1.0), Slide::VoicePingMix);

    // 2. 7 Creative Voice FX pills in two balanced rows (4 + 3).
    let fx_card = a.cut_top(116.0);
    a.cut_top(8.0);
    draw_fx_card_frame(ui, fx_card, d.fx != VoiceFx::Studio);
    let mut fi = fx_card.inset(12.0, 10.0);
    let mut fh = fi.cut_top(20.0);
    ui.p.icon(g::EFFECTS_WAND, fh.cut_left(16.0), 14.0, c.accent);
    fh.cut_left(6.0);
    ui.text(tr("Voice Effect"), fh, 12.5, 700, c.dim);
    fi.cut_top(8.0);

    let r1 = fi.cut_top(30.0);
    fi.cut_top(6.0);
    let r2 = fi.cut_top(30.0);
    for (fx_slice, row_rect) in [(&VoiceFx::ALL[..4], r1), (&VoiceFx::ALL[4..], r2)] {
        for (&fx, cell) in fx_slice.iter().zip(row_rect.columns(fx_slice.len(), 6.0)) {
            let on = d.fx == fx;
            ui.p.fill(cell, 12.0, if on { c.accent } else { c.well });
            ui.center(
                tr(fx.display_name()),
                cell.inset(4.0, 0.0),
                11.8,
                if on { 700 } else { 600 },
                if on { c.on_accent } else { c.text },
            );
            ui.spot(cell, tr(fx.display_name()), 12.0, dsp_act(move |s| s.fx = fx)).role = Role::Radio(on);
        }
    }

    // 3. Combined Effect Mix & Pitch card.
    let mix_card = a.cut_top(128.0);
    ui.card(mix_card);
    let mut mi = mix_card.inset(13.0, 10.0);
    draw_compact_slider_row(
        ui,
        &mut mi,
        tr("Effect Mix"),
        &format!("{}%", (d.fx_mix * 100.0).round() as i32),
        d.fx_mix.clamp(0.0, 1.0),
        Slide::VoiceFxMix,
    );
    mi.cut_top(4.0);
    draw_compact_slider_row(
        ui,
        &mut mi,
        tr("Pitch"),
        &format!("{:+.1} st", d.pitch_semitones),
        norm(d.pitch_semitones, -12.0, 12.0),
        Slide::VoicePitch,
    );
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
        st.panel_back.push(What::Call);
        let (w, h) = size(&st, ctx);
        assert!(w <= ctx.w && h <= ctx.h);

        // Verify Screen 1 (`VoicePage::Mixer`) + Screen 2 (`VoicePage::Fx` across all 3 tabs).
        for (page, tab) in [
            (VoicePage::Mixer, VoiceTab::Dynamics),
            (VoicePage::Fx, VoiceTab::Dynamics),
            (VoicePage::Fx, VoiceTab::Tone),
            (VoicePage::Fx, VoiceTab::Effects),
        ] {
            st.voice.page = page;
            st.voice.section = tab;
            gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
                p.inner(rect(0.0, 0.0, w, h), |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    draw(&mut ui);
                    assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::PanelBack)));
                    if page == VoicePage::Mixer {
                        assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceSetPage(VoicePage::Fx))));
                        assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::VoiceDeletePreset(_))));
                    } else {
                        assert!(ui.out.sprites.iter().any(|s| matches!(s.draw, Drawn::TabPill { .. })));
                    }
                    let (br, bh) = ui.out.body.expect("voice body");
                    if page == VoicePage::Fx && tab == VoiceTab::Tone {
                        assert!(bh >= 740.0, "Tone tab must expose full scroll height, got {bh}");
                    }
                    p.inner(rect(br.x, br.y, br.w, bh), |p| {
                        let mut bui = Ui::new(p, &st, ctx);
                        body(&mut bui);
                    });
                })
            })
            .unwrap();
        }
    }
}
