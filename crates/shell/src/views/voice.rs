//! Compact Coda / VoxMix Voice Mixer (`What::Voice`):
//! studio-clean real-time microphone DSP chain (Noise Gate, AI Noise Reduction, De-Esser,
//! Compressor, 3-Band EQ, 7 Creative Voice FX, Virtual Output routing, Monitor sidetone, and
//! compact Single-App audio routing) with persistent presets and lock-free 30Hz live meters.
use super::ai::fit_line;
use crate::state::*;
use crate::ui::*;
use lumo_compose::Align;
use lumo_core::config::{VoiceDspSettings, VoiceFx};
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use std::rc::Rc;

const W: f32 = 434.0;
const H: f32 = 556.0;
const PAD: f32 = 16.0;

pub fn size(_st: &State, ctx: Ctx) -> (f32, f32) {
    (W.min(ctx.w - 24.0), H.min(ctx.h - 48.0))
}

fn db_to_frac(db: f32) -> f32 {
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

fn norm(v: f32, lo: f32, hi: f32) -> f32 {
    ((v - lo) / (hi - lo).max(0.0001)).clamp(0.0, 1.0)
}

fn tab_label(t: VoiceTab) -> &'static str {
    match t {
        VoiceTab::Clean => tr("Clean"),
        VoiceTab::Tone => tr("Tone"),
        VoiceTab::Effects => tr("Effects"),
        VoiceTab::Routing => tr("Routing"),
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));

    // Header: optional `<` Back + Voice Mixer icon badge + title + Live/Off status + Power toggle.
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
    let live_on = st.cfg.voice.enabled;
    let badge_col = if live_on { c.good } else { c.accent };
    ui.p.fill(badge, 10.0, badge_col.alpha(if c.dark { 0.20 } else { 0.14 }));
    ui.p.icon(g::VOICE_MIXER, badge, 17.5, badge_col);
    head.cut_left(10.0);

    // Right: power toggle switch + compact Live / Off pill.
    let pwr_r = head.cut_right(44.0).center(42.0, 24.0);
    ui.p.toggle_switch(pwr_r, live_on, &c, true);
    ui.spot(pwr_r, tr("Voice Mixer"), 12.0, Act::VoiceTogglePower).role = Role::Toggle(live_on);
    head.cut_right(8.0);

    let status_lbl = if live_on { tr("Live") } else { tr("Off") };
    let sw = (ui.p.measure(status_lbl, 11.2, 700).ceil() + 22.0).max(46.0);
    let status_r = head.cut_right(sw).center(sw, 22.0);
    let scol = if live_on { c.good } else { c.faint };
    ui.p.fill(status_r, 11.0, scol.alpha(if c.dark { 0.18 } else { 0.12 }));
    if live_on {
        ui.p.circle(status_r.x + 9.0, status_r.cy(), 3.0, c.good);
        ui.text(status_lbl, rect(status_r.x + 15.0, status_r.y, status_r.w - 19.0, status_r.h), 11.2, 700, c.good);
    } else {
        ui.center(status_lbl, status_r, 11.2, 700, c.dim);
    }
    head.cut_right(6.0);

    ui.enter_heading("voice:hdr:title", tr("Voice Mixer"), head, 17.5, 800, c.text, Align::Left);

    // Compact Live Meter Strip (`In` / `Out` dB + `Gate` dot + `GR` indicator).
    draw_meter_strip(ui, a.cut_top(48.0));
    a.cut_top(10.0);

    // Quick Preset Strip + optional inline Save Preset input.
    draw_preset_strip(ui, &mut a);

    if let Some(err) = &st.voice.error {
        let eb = a.cut_top(28.0);
        a.cut_top(8.0);
        ui.p.fill(eb, 10.0, c.bad.alpha(if c.dark { 0.18 } else { 0.12 }));
        ui.text(&fit_line(ui, err, eb.w - 16.0, 11.4, 600), eb.inset(8.0, 0.0), 11.4, 600, c.bad);
    }

    // 4-tab compact segmented bar (`Clean`, `Tone`, `Effects`, `Routing`).
    let tabs: Vec<(String, bool, Act)> = VoiceTab::ALL
        .iter()
        .map(|&t| (tab_label(t).to_string(), st.voice.section == t, Act::VoiceSetTab(t)))
        .collect();
    ui.segments(a.cut_top(34.0), &tabs);
    a.cut_top(10.0);

    let total_h = body_height(st).max(a.h);
    ui.out.body = Some((a, total_h));
}

fn draw_meter_strip(ui: &Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let m = &st.voice.meters;
    let active = st.cfg.voice.enabled;
    ui.card(r);
    let mut inner = r.inset(12.0, 8.0);

    // Right status chips: Gate open dot + GR dB readout.
    let gr_txt = if active && m.gr_db < -0.2 {
        format!("GR {:.1}", m.gr_db)
    } else {
        "GR 0.0".to_string()
    };
    let gw = (ui.p.measure(&gr_txt, 10.8, 700).ceil() + 14.0).max(52.0);
    let mut right = inner.cut_right(gw.max(58.0));
    let gate_row = right.cut_top(15.0);
    let gate_on = active && m.gate_open;
    ui.p.circle(gate_row.x + 5.0, gate_row.cy(), 3.2, if gate_on { c.good } else { c.faint });
    ui.text(tr("Gate"), rect(gate_row.x + 12.0, gate_row.y, gate_row.w - 12.0, gate_row.h), 10.5, 700, if gate_on { c.good } else { c.dim });
    right.cut_top(2.0);
    ui.text(&gr_txt, right, 10.5, 700, if active && m.gr_db < -1.0 { c.warn } else { c.dim });
    inner.cut_right(10.0);

    // Two sleek horizontal dB bars (`In` and `Out`).
    let in_frac = if active { db_to_frac(m.in_db) } else { 0.0 };
    let out_frac = if active { db_to_frac(m.out_db) } else { 0.0 };
    for (idx, (lbl, frac, col)) in [
        (tr("In"), in_frac, c.accent),
        (tr("Out"), out_frac, c.good),
    ]
    .into_iter()
    .enumerate()
    {
        let mut row = inner.cut_top(14.0);
        if idx == 0 {
            inner.cut_top(4.0);
        }
        ui.text(lbl, row.cut_left(26.0), 10.8, 700, c.dim);
        let track = rect(row.x, row.cy() - 3.0, row.w, 6.0);
        ui.p.fill(track, 3.0, c.track);
        let fw = (track.w * frac).clamp(0.0, track.w);
        if fw > 1.5 {
            let meter_col = if frac > 0.90 { c.bad } else if frac > 0.78 { c.warn } else { col };
            ui.p.fill(rect(track.x, track.y, fw.max(6.0), track.h), 3.0, meter_col);
        }
    }
}

fn draw_preset_strip(ui: &mut Ui, a: &mut Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut row = a.cut_top(28.0);
    a.cut_top(8.0);

    // Right `+` save preset button.
    let plus_w = 28.0;
    let plus_r = row.cut_right(plus_w).center(26.0, 26.0);
    ui.p.circle(plus_r.cx(), plus_r.cy(), 13.0, if st.voice.creating_preset { c.accent } else { c.card });
    ui.p.icon(g::PLUS, plus_r, 13.5, if st.voice.creating_preset { c.on_accent } else { c.text });
    let act = if st.voice.creating_preset { Act::VoiceSavePresetCancel } else { Act::VoiceSavePresetStart };
    ui.spot(plus_r, tr("Save preset"), 13.0, act).tip = Some(tr("Save preset").into());
    row.cut_right(6.0);

    let mut x = row.x;
    for preset in &st.cfg.voice.presets {
        let rem = row.right() - x;
        if rem < 44.0 {
            break;
        }
        let on = st.cfg.voice.active_preset == preset.id;
        let del_extra = if preset.custom { 18.0 } else { 0.0 };
        let short_name = if st.cfg.voice.presets.len() >= 4 && !preset.custom {
            preset.name.split_whitespace().next().unwrap_or(&preset.name)
        } else {
            preset.name.as_str()
        };
        let w = (ui.p.measure(short_name, 11.2, 700).ceil() + 20.0 + del_extra).min(rem).min(116.0);
        let pill = rect(x, row.y, w, 26.0);
        ui.p.fill(pill, 13.0, if on { c.accent } else { c.card });
        // Primary select spot FIRST, optional custom delete `×` spot SECOND!
        ui.spot(pill, &preset.name, 13.0, Act::VoiceSelectPreset(preset.id.clone())).role = Role::Radio(on);

        let text_r = if preset.custom {
            rect(pill.x + 9.0, pill.y, (pill.w - 26.0).max(16.0), pill.h)
        } else {
            pill.inset(8.0, 0.0)
        };
        let fitted = fit_line(ui, short_name, text_r.w, 11.2, if on { 700 } else { 600 });
        if preset.custom {
            ui.text(&fitted, text_r, 11.2, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
            let xr = rect(pill.right() - 20.0, pill.cy() - 8.0, 16.0, 16.0);
            ui.p.icon(g::CLOSE, xr, 10.5, if on { c.on_accent.alpha(0.85) } else { c.dim });
            ui.spot(xr, tr("Delete"), 8.0, Act::VoiceDeletePreset(preset.id.clone())).tip = Some(tr("Delete").into());
        } else {
            ui.center(&fitted, text_r, 11.2, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
        }
        x += w + 5.0;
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
    match st.voice.section {
        VoiceTab::Clean => 3.0 * 88.0 + 16.0,
        VoiceTab::Tone => 168.0 + 168.0 + 76.0 + 20.0,
        VoiceTab::Effects => 116.0 + 76.0 + 76.0 + 20.0,
        VoiceTab::Routing => {
            let inputs = st.voice.devices.iter().filter(|d| d.is_input).count().clamp(1, 4);
            let outputs = st.voice.devices.iter().filter(|d| !d.is_input).count().clamp(1, 4);
            let apps = st.voice.routable_apps.len().clamp(1, 4);
            (inputs as f32 * 38.0 + 36.0)
                + (outputs as f32 * 38.0 + 68.0)
                + 112.0
                + (apps as f32 * 38.0 + 104.0)
                + 24.0
        }
    }
}

pub fn body(ui: &mut Ui) {
    match ui.st.voice.section {
        VoiceTab::Clean => draw_clean_tab(ui),
        VoiceTab::Tone => draw_tone_tab(ui),
        VoiceTab::Effects => draw_effects_tab(ui),
        VoiceTab::Routing => draw_routing_tab(ui),
    }
}

fn dsp_act(f: impl Fn(&mut VoiceDspSettings) + 'static) -> Act {
    Act::VoiceSetDsp(Rc::new(f))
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
    ui.card(r);
    let mut inner = r.inset(13.0, 10.0);
    let mut top = inner.cut_top(26.0);
    let tog = top.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(tog, on, &c, true);
    ui.spot(tog, title, 11.0, toggle_act).role = Role::Toggle(on);
    top.cut_right(8.0);
    let rw = ui.p.measure(readout, 11.8, 700).ceil() + 6.0;
    ui.right(readout, top.cut_right(rw), 11.8, 700, if on { c.accent } else { c.dim });
    top.cut_right(6.0);
    ui.text(title, top, 13.4, 700, if on { c.text } else { c.dim });

    inner.cut_top(8.0);
    let sbar = inner.cut_top(28.0);
    ui.slider(sbar, val_norm, None, title, slide);
}

fn draw_compact_slider_row(ui: &mut Ui, a: &mut Rect, label: &str, readout: &str, val_norm: f32, slide: Slide) {
    let c = ui.c;
    let mut head = a.cut_top(18.0);
    let rw = ui.p.measure(readout, 11.2, 700).ceil() + 6.0;
    ui.right(readout, head.cut_right(rw), 11.2, 700, c.text);
    ui.text(label, head, 11.6, 600, c.dim);
    a.cut_top(3.0);
    ui.slider(a.cut_top(24.0), val_norm, None, label, slide);
    a.cut_top(6.0);
}

fn draw_clean_tab(ui: &mut Ui) {
    let d = &ui.st.cfg.voice.dsp;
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
}

fn draw_tone_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let d = &st.cfg.voice.dsp;
    let mut a = ui.p.area();

    // Compressor card.
    let comp_card = a.cut_top(196.0);
    a.cut_top(8.0);
    ui.card(comp_card);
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

    // 3-Band EQ card.
    let eq_card = a.cut_top(196.0);
    a.cut_top(8.0);
    ui.card(eq_card);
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

    // Input Gain card.
    let gain_card = a.cut_top(74.0);
    ui.card(gain_card);
    let mut gi = gain_card.inset(13.0, 10.0);
    draw_compact_slider_row(
        ui,
        &mut gi,
        tr("Input Gain"),
        &format!("{}%", (st.cfg.voice.input_gain * 100.0).round() as i32),
        norm(st.cfg.voice.input_gain, 0.0, 2.0),
        Slide::VoiceInputGain,
    );
}

fn draw_effects_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let d = &st.cfg.voice.dsp;
    let mut a = ui.p.area();

    // 7 Creative Voice FX pills in two balanced rows (4 + 3).
    let fx_card = a.cut_top(114.0);
    a.cut_top(10.0);
    ui.card(fx_card);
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
            ui.center(tr(fx.display_name()), cell.inset(4.0, 0.0), 11.8, if on { 700 } else { 600 }, if on { c.on_accent } else { c.text });
            ui.spot(cell, tr(fx.display_name()), 12.0, dsp_act(move |s| s.fx = fx)).role = Role::Radio(on);
        }
    }

    // Effect Mix slider card.
    let mix_card = a.cut_top(74.0);
    a.cut_top(10.0);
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

    // Pitch slider card.
    let pitch_card = a.cut_top(74.0);
    ui.card(pitch_card);
    let mut pi = pitch_card.inset(13.0, 10.0);
    draw_compact_slider_row(
        ui,
        &mut pi,
        tr("Pitch"),
        &format!("{:+.1} st", d.pitch_semitones),
        norm(d.pitch_semitones, -12.0, 12.0),
        Slide::VoicePitch,
    );
}

fn draw_routing_tab(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();

    // 1. Microphone Input section.
    let inputs: Vec<_> = st.voice.devices.iter().filter(|d| d.is_input).take(4).collect();
    let mut h1 = a.cut_top(22.0);
    let ref_w = ui.p.measure(tr("Refresh"), 11.0, 700).ceil() + 16.0;
    let ref_b = h1.cut_right(ref_w).center(ref_w, 20.0);
    ui.p.fill(ref_b, 10.0, c.card);
    ui.center(tr("Refresh"), ref_b, 11.0, 700, c.accent);
    ui.spot(ref_b, tr("Refresh"), 10.0, Act::VoiceRefreshDevices);
    ui.text(tr("Microphone"), h1, 12.0, 700, c.dim);
    a.cut_top(4.0);

    let in_card = a.cut_top(inputs.len().max(1) as f32 * 36.0 + 8.0);
    a.cut_top(10.0);
    ui.card(in_card);
    let mut ic = in_card.inset(8.0, 4.0);
    if inputs.is_empty() {
        ui.center(tr("No microphones found"), ic, 12.0, 500, c.faint);
    } else {
        for d in inputs {
            let row = ic.cut_top(36.0);
            let on = st.cfg.voice.input_device == d.id || (st.cfg.voice.input_device.is_empty() && d.is_default);
            if on {
                ui.p.fill(row.inset(0.0, 2.0), 10.0, c.accent.alpha(if c.dark { 0.16 } else { 0.12 }));
            }
            ui.spot(row, &d.name, 10.0, Act::VoiceSelectInput(d.id.clone())).role = Role::Radio(on);
            let mut r = row.inset(8.0, 0.0);
            ui.p.icon(g::MIC, r.cut_left(18.0), 14.5, if on { c.accent } else { c.dim });
            r.cut_left(8.0);
            if on {
                ui.p.icon(g::CHECK, r.cut_right(16.0), 13.0, c.accent);
                r.cut_right(4.0);
            }
            ui.text(&fit_line(ui, &d.name, r.w, 12.2, if on { 700 } else { 500 }), r, 12.2, if on { 700 } else { 500 }, c.text);
        }
    }

    // 2. Virtual Output section (detects VB-Cable / Virtual Audio Cable; offers install CTA if absent).
    let outputs: Vec<_> = st.voice.devices.iter().filter(|d| !d.is_input).collect();
    let has_virtual = outputs.iter().any(|d| d.is_virtual);
    ui.text(tr("Virtual Output"), a.cut_top(22.0), 12.0, 700, c.dim);
    a.cut_top(4.0);
    let shown_vouts: Vec<_> = outputs.iter().copied().take(4).collect();
    let extra_v = if !has_virtual { 38.0 } else { 0.0 };
    let vo_card = a.cut_top(shown_vouts.len().max(1) as f32 * 36.0 + 8.0 + extra_v);
    a.cut_top(10.0);
    ui.card(vo_card);
    let mut vc = vo_card.inset(8.0, 4.0);
    for d in shown_vouts {
        let row = vc.cut_top(36.0);
        let on = st.cfg.voice.virtual_output == d.id;
        if on {
            ui.p.fill(row.inset(0.0, 2.0), 10.0, c.accent.alpha(if c.dark { 0.16 } else { 0.12 }));
        }
        ui.spot(row, &d.name, 10.0, Act::VoiceSelectVirtualOut(d.id.clone())).role = Role::Radio(on);
        let mut r = row.inset(8.0, 0.0);
        ui.p.icon(g::VOICE_MIXER, r.cut_left(18.0), 14.5, if d.is_virtual { c.good } else { c.dim });
        r.cut_left(8.0);
        if d.is_virtual {
            let vw = ui.p.measure(tr("Virtual"), 10.2, 700).ceil() + 12.0;
            let vp = r.cut_right(vw).center(vw, 18.0);
            ui.p.fill(vp, 9.0, c.good.alpha(if c.dark { 0.20 } else { 0.14 }));
            ui.center(tr("Virtual"), vp, 10.2, 700, c.good);
            r.cut_right(6.0);
        }
        ui.text(&fit_line(ui, &d.name, r.w, 12.2, if on { 700 } else { 500 }), r, 12.2, if on { 700 } else { 500 }, c.text);
    }
    if !has_virtual {
        vc.cut_top(4.0);
        let btn = vc.cut_top(30.0);
        ui.p.fill(btn, 15.0, c.accent.alpha(if c.dark { 0.20 } else { 0.14 }));
        ui.center(tr("Install virtual cable"), btn, 11.8, 700, c.accent);
        ui.spot(btn, tr("Install virtual cable"), 15.0, Act::VoiceInstallVirtualCable);
    }

    // 3. Monitor (hear yourself) card.
    let mon_card = a.cut_top(102.0);
    a.cut_top(10.0);
    ui.card(mon_card);
    let mut mc = mon_card.inset(12.0, 10.0);
    let mut mh = mc.cut_top(26.0);
    let mtog = mh.cut_right(42.0).center(40.0, 22.0);
    ui.p.toggle_switch(mtog, st.cfg.voice.monitor_on, &c, true);
    ui.spot(mtog, tr("Monitor"), 11.0, Act::VoiceToggleMonitor).role = Role::Toggle(st.cfg.voice.monitor_on);
    ui.p.icon(
        if st.cfg.voice.monitor_on { g::HEADPHONES_MONITOR } else { g::HEADPHONES_OFF },
        mh.cut_left(18.0),
        15.0,
        if st.cfg.voice.monitor_on { c.accent } else { c.dim },
    );
    mh.cut_left(7.0);
    ui.text(tr("Monitor"), mh, 13.2, 700, c.text);
    mc.cut_top(6.0);
    draw_compact_slider_row(
        ui,
        &mut mc,
        tr("Monitor Gain"),
        &format!("{}%", (st.cfg.voice.monitor_gain * 100.0).round() as i32),
        norm(st.cfg.voice.monitor_gain, 0.0, 2.0),
        Slide::VoiceMonitorGain,
    );

    // 4. Compact Single-App Audio Routing card (`Off` + 1 running audio app + mix gain).
    ui.text(tr("Route 1 App to Virtual Mic"), a.cut_top(22.0), 12.0, 700, c.dim);
    a.cut_top(4.0);
    let app_rows = st.voice.routable_apps.len().min(4);
    let app_card = a.cut_top(92.0 + app_rows as f32 * 34.0);
    ui.card(app_card);
    let mut ac = app_card.inset(10.0, 8.0);

    // Off pill + running apps.
    let off_row = ac.cut_top(30.0);
    let off_on = st.cfg.voice.routed_app.is_none();
    if off_on {
        ui.p.fill(off_row, 9.0, c.accent.alpha(if c.dark { 0.16 } else { 0.12 }));
    }
    ui.spot(off_row, tr("None"), 9.0, Act::VoiceSelectRoutedApp(None)).role = Role::Radio(off_on);
    ui.text(tr("Off (mic only)"), off_row.inset(8.0, 0.0), 12.0, if off_on { 700 } else { 500 }, if off_on { c.accent } else { c.dim });

    for app in st.voice.routable_apps.iter().take(4) {
        let row = ac.cut_top(34.0);
        let on = st.cfg.voice.routed_app.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(&app.exe));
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
        ui.text(&fit_line(ui, &app.name, r.w, 12.2, if on { 700 } else { 500 }), r, 12.2, if on { 700 } else { 500 }, c.text);
    }
    ac.cut_top(6.0);
    draw_compact_slider_row(
        ui,
        &mut ac,
        tr("App Mix Gain"),
        &format!("{}%", (st.cfg.voice.routed_app_gain * 100.0).round() as i32),
        norm(st.cfg.voice.routed_app_gain, 0.0, 1.5),
        Slide::VoiceRoutedAppGain,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_mixer_renders_all_tabs_cleanly_in_bounds() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let gfx = lumo_compose::Gfx::new().unwrap();
        let ctx = Ctx { apps: 6, monitor: 0, w: 1366.0, h: 768.0 };
        let mut st = State::new(Default::default(), look);
        st.cfg.voice.enabled = true;
        st.panel_back.push(What::Call);
        let (w, h) = size(&st, ctx);
        assert!(w <= ctx.w && h <= ctx.h);
        for tab in VoiceTab::ALL {
            st.voice.section = tab;
            gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
                p.inner(rect(0.0, 0.0, w, h), |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    draw(&mut ui);
                    assert!(ui.out.spots.iter().any(|s| matches!(s.act, Act::PanelBack)));
                    let (br, bh) = ui.out.body.expect("voice body");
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
