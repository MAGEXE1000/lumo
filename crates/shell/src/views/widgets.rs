//! The panels that open above the smaller islands.
use super::bar::*;
use crate::state::*;
use crate::ui::*;
use lumo_core::config::{Count, Island, Seat};
use lumo_core::date::{Date, DAY};
use lumo_core::i18n::{plural, span, tr, weekday, weekday_short};
use lumo_core::usage::{seats, Plan, Window};
use lumo_core::{rect, Rect};
use lumo_platform::media::{Button, Cmd, Player};
use lumo_platform::wins::Win;

const PAD: f32 = 16.0;
const TOP: usize = 6;
const TRANSPORT: f32 = 40.0;
/// One window among those of an app — compact Smooth proportions (192×136 DIP).
pub const PREVIEW: (f32, f32) = (192.0, 136.0);
const PREVIEW_STEP_X: f32 = 198.0;
const PREVIEW_STEP_Y: f32 = 142.0;
const MEM_ROW_H: f32 = 56.0;
const STARTUP_ROW_H: f32 = 60.0;
const MEM_COLORS: [lumo_core::color::Color; 7] = [
    lumo_core::color::rgb(0x38bdf8),
    lumo_core::color::rgb(0xa855f7),
    lumo_core::color::rgb(0xf97316),
    lumo_core::color::rgb(0xec4899),
    lumo_core::color::rgb(0x2dd4bf),
    lumo_core::color::rgb(0xfacc15),
    lumo_core::color::rgb(0x818cf8),
];

fn memory_entries(st: &State) -> Vec<(String, String, String, u64, bool)> {
    if !st.memory_apps.is_empty() {
        return st
            .memory_apps
            .iter()
            .map(|m| {
                let name = if m.name.trim().is_empty() { st.app_name(&m.exe) } else { m.name.clone() };
                let icon = if m.icon_key.is_empty() { m.exe.clone() } else { m.icon_key.clone() };
                (name, m.exe.clone(), icon, m.memory, m.can_close)
            })
            .collect();
    }
    st.top
        .iter()
        .map(|p| (st.app_name(&p.exe), p.exe.clone(), p.exe.clone(), p.memory, can_close_exe(&p.exe)))
        .collect()
}

fn memory_body_height(st: &State) -> f32 {
    let apps = memory_entries(st).len().max(1);
    let startup_rows = st.startup_apps.len().max(1);
    apps as f32 * MEM_ROW_H + 14.0 + 26.0 + startup_rows as f32 * STARTUP_ROW_H + 14.0 + 106.0 + 8.0
}

pub fn size(st: &State, ctx: Ctx, w: &What) -> (f32, f32) {
    let max = ctx.h - 90.0;
    match w {
        What::Weather => (424.0, if st.weather_menu { 476.0 } else { 434.0 }),
        What::Windows(id) => {
            let n = st.windows_on(id, ctx.monitor).len().max(1);
            let cols = n.min(4) as f32;
            let keys = if preview_player(st, id).is_some() { TRANSPORT } else { 0.0 };
            (cols * PREVIEW_STEP_X + 14.0, (n.div_ceil(4) as f32 * PREVIEW_STEP_Y + 14.0 + keys).min(max))
        }
        What::Widget(i) => match i {
            Island::Memory => (388.0, (PAD * 2.0 + 36.0 + 10.0 + 38.0 + 10.0 + memory_body_height(st).min(486.0)).min(max)),
            Island::Cpu => (348.0, PAD * 2.0 + 30.0 + 92.0 + 34.0 + TOP as f32 * 40.0),
            Island::Network => (340.0, PAD * 2.0 + 30.0 + 150.0 + 66.0),
            Island::Disk => (330.0, PAD * 2.0 + 34.0 + st.stats.disks.len().max(1) as f32 * 72.0 + 40.0),
            Island::Ai => {
                let entries = ai_entries(st);
                let h = if entries.is_empty() { 210.0 } else { ai_entries_height(&entries, utc(st)) - 10.0 };
                (404.0, (PAD * 2.0 + 34.0 + h).min(max).min(620.0))
            }
            Island::Github => (400.0, 260.0),
            Island::ScreenTime => (350.0, PAD * 2.0 + 40.0 + 60.0 + 118.0 + 8.0 + 6.0 * 38.0),
            Island::Wallpaper => (440.0, 460.0f32.min(max)),
            Island::Apps => {
                let n = st.tasks_on(ctx.monitor).len().saturating_sub(ctx.apps).max(1);
                (n.min(5) as f32 * 84.0 + 24.0, (n.div_ceil(5) as f32 * 86.0 + 24.0).min(max))
            }
            _ => (300.0, 200.0),
        },
        _ => (300.0, 200.0),
    }
}

fn title(ui: &mut Ui, a: &mut Rect, s: &str, right: &str) {
    let mut h = a.cut_top(24.0);
    a.cut_top(6.0);
    if !right.is_empty() {
        let w = ui.p.measure(right, 12.5, 400) + 4.0;
        ui.enter_text_line("widget:hdr:right", right, h.cut_right(w), 12.5, 400, ui.c.dim, lumo_compose::Align::Right, 1);
    }
    ui.enter_heading("widget:hdr:title", s, h, 15.0, 700, ui.c.text, lumo_compose::Align::Left);
}

pub fn draw(ui: &mut Ui, w: &What) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    if matches!(w, What::Weather | What::Widget(_)) {
        ui.out.entrance = Some(Entrance::card(0));
    }
    let i = match w {
        What::Weather => return weather(ui, a),
        What::Windows(id) => return app_windows(ui, id),
        What::Carried(h) => {
            if let Some(w) = st.wins.iter().find(|w| w.hwnd == *h) {
                preview(ui, w, ui.p.area(), false, None);
            }
            return;
        }
        What::Widget(i) => *i,
        _ => return,
    };
    match i {
        Island::Memory => {
            let s = &st.stats;
            let v = if s.mem_total > 0 { s.mem_used as f32 / s.mem_total as f32 } else { 0.0 };
            let mut h = a.cut_top(36.0);
            a.cut_top(10.0);
            let back = h.cut_left(34.0).center(34.0, 34.0);
            ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
            ui.p.icon(g::LEFT, back, 16.5, c.text);
            ui.spot(back, tr("Back"), 17.0, Act::Open(What::Home));
            h.cut_left(10.0);
            let right = format!("{} / {}", bytes(s.mem_used), bytes(s.mem_total));
            let rw = ui.p.measure(&right, 12.5, 600) + 6.0;
            let tm_r = h.cut_right(30.0).center(28.0, 28.0);
            ui.p.circle(tm_r.cx(), tm_r.cy(), 14.0, c.card);
            ui.p.icon(g::ACTIVITY, tm_r, 14.5, c.text);
            ui.spot(tm_r, tr("Task Manager"), 14.0, Act::Open(What::Tasks)).tip = Some(tr("Task Manager").into());
            h.cut_right(6.0);
            ui.enter_text_line("mem:hdr:usage", &right, h.cut_right(rw), 12.5, 600, c.dim, lumo_compose::Align::Right, 1);
            ui.enter_heading("mem:hdr:title", tr("Memory"), h, 18.0, 700, c.text, lumo_compose::Align::Left);

            // Multi-segment horizontal RAM usage bar whose colors match each app's row dot.
            let bar_wrap = a.cut_top(38.0);
            a.cut_top(10.0);
            let bar = rect(bar_wrap.x, bar_wrap.y + 2.0, bar_wrap.w, 11.0);
            ui.p.fill(bar, 5.5, c.track);
            let entries = memory_entries(st);
            let total_mem = s.mem_total.max(s.mem_used).max(1) as f32;
            let mut sx = bar.x;
            ui.p.clip(bar);
            for (idx, (_, _, _, mem, _)) in entries.iter().take(MEM_COLORS.len()).enumerate() {
                let sw = ((*mem as f32 / total_mem) * bar.w).max(0.0);
                if sw >= 2.0 && sx < bar.right() {
                    let seg_w = sw.min(bar.right() - sx);
                    ui.p.fill(rect(sx, bar.y, seg_w, bar.h), 0.0, MEM_COLORS[idx]);
                    sx += seg_w + 1.5;
                }
            }
            let used_end = bar.x + (bar.w * v.clamp(0.0, 1.0));
            if sx < used_end {
                ui.p.fill(rect(sx, bar.y, (used_end - sx).max(0.0), bar.h), 0.0, c.faint);
            }
            ui.p.unclip();

            let used_lbl = format!("{} {}", percent(v), tr("in use"));
            let free_bytes = s.mem_total.saturating_sub(s.mem_used);
            let free_lbl = tr("{} free").replace("{}", &bytes(free_bytes));
            let fw = ui.p.measure(&free_lbl, 12.0, 600) + 4.0;
            let meta = rect(bar_wrap.x, bar.bottom() + 6.0, bar_wrap.w, 18.0);
            ui.right(&free_lbl, rect(meta.right() - fw, meta.y, fw, meta.h), 12.0, 600, c.dim);
            ui.text(&used_lbl, rect(meta.x, meta.y, (meta.w - fw - 6.0).max(40.0), meta.h), 12.0, 600, c.dim);

            ui.out.body = Some((a, memory_body_height(st)));
        }
        Island::Cpu => {
            title(ui, &mut a, tr("Processor"), "");
            let mut r = a.cut_top(80.0);
            a.cut_top(12.0);
            ui.card(r);
            r = r.inset(14.0, 12.0);
            ui.text(&percent(st.stats.cpu), r.cut_left(86.0), 26.0, 600, c.text);
            let mut h: Vec<f32> = st.cpu.iter().copied().collect();
            while h.len() < 60 {
                h.insert(0, 0.0);
            }
            ui.p.chart(r, &h, 2.0, load_color(&c, st.stats.cpu), true);
            top(ui, a, false);
        }
        Island::Network => {
            title(ui, &mut a, tr("Network"), if st.net.name.is_empty() { tr("Not connected") } else { &st.net.name });
            let r = a.cut_top(138.0);
            a.cut_top(12.0);
            ui.card(r);
            let peak = st.traffic.iter().flat_map(|t| [t.0, t.1]).fold(64.0 * 1024.0, f32::max);
            for (k, col) in [(0, c.accent), (1, c.good)] {
                let mut h: Vec<f32> = st.traffic.iter().map(|t| if k == 0 { t.0 } else { t.1 } / peak).collect();
                while h.len() < 60 {
                    h.insert(0, 0.0);
                }
                ui.p.chart(r.inset(12.0, 16.0), &h, 2.0, col, k == 0);
            }
            ui.right(&speed(peak as f64), rect(r.x, r.y + 5.0, r.w - 10.0, 14.0), 10.5, 400, c.faint);
            for (r, (l, v, col)) in a.columns(2, 10.0).into_iter().zip([(tr("Download"), st.stats.down, c.accent), (tr("Upload"), st.stats.up, c.good)]) {
                ui.card(r);
                ui.p.circle(r.x + 17.0, r.y + 21.0, 4.0, col);
                ui.text(l, rect(r.x + 28.0, r.y + 11.0, r.w - 34.0, 18.0), 12.0, 400, c.dim);
                ui.text(&speed(v), rect(r.x + 14.0, r.y + 31.0, r.w - 20.0, 22.0), 15.0, 600, c.text);
            }
        }
        Island::Disk => {
            title(ui, &mut a, tr("Disks"), "");
            a.cut_top(4.0);
            for d in &st.stats.disks {
                let r = a.cut_top(72.0).inset(0.0, 4.0);
                ui.card(r);
                let mut q = r.inset(14.0, 11.0);
                let name = if d.label.is_empty() { format!("{} {}:", tr("Disk"), d.letter) } else { format!("{} ({}:)", d.label, d.letter) };
                let mut t = q.cut_top(20.0);
                ui.right(&format!("{} · {}", tr("{} active").replace("{}", &percent(d.busy)), tr("{} free").replace("{}", &bytes(d.free))), t.cut_right(180.0), 12.0, 400, c.dim);
                ui.text(&name, t, 13.0, 600, c.text);
                let b = rect(q.x, q.bottom() - 13.0, q.w, 13.0);
                let v = 1.0 - d.free as f32 / d.total.max(1) as f32;
                ui.wavy_progress(format!("disk:bar:{}", d.letter), b, v, load_color(&c, v), c.track, d.busy > 0.35);
                ui.spot(r, &name, 16.0, Act::Url(format!("{}:\\", d.letter)));
            }
            a.cut_top(6.0);
            ui.button(a.cut_top(34.0), None, tr("Free up space"), Kind::Normal, Act::Url("ms-settings:storagesense".into()));
        }
        Island::Ai => limits(ui, a),
        Island::Github => github(ui, a),
        Island::ScreenTime => screen(ui, a),
        Island::Wallpaper => {
            title(ui, &mut a, tr("Wallpaper"), "");
            a.cut_top(4.0);
            let foot = a.cut_bottom(34.0);
            a.cut_bottom(10.0);
            ui.button(foot, None, tr("Personalisation"), Kind::Normal, Act::Url("ms-settings:personalization-background".into()));
            ui.out.body = Some((a, st.wallpapers.len().div_ceil(3) as f32 * 88.0));
        }
        Island::Apps => {
            let tasks = st.tasks_on(ui.ctx.monitor);
            let rest = &tasks[ui.ctx.apps.min(tasks.len())..];
            for (n, t) in rest.iter().enumerate() {
                let r = rect(12.0 + (n % 5) as f32 * 84.0, 12.0 + (n / 5) as f32 * 86.0, 84.0, 86.0).inset(2.0, 2.0);
                let name = st.app_name(&t.id);
                let s = ui.spot(r, &name, 14.0, Act::App(t.id.clone()));
                s.alt = Act::Open(What::Menu(Menu::App(t.id.clone())));
                ui.picture(&IconRef::App(t.id.clone()), rect(r.cx() - 18.0, r.y + 12.0, 36.0, 36.0));
                ui.center(&name, rect(r.x + 4.0, r.bottom() - 26.0, r.w - 8.0, 18.0), 11.5, 400, c.text);
                if !t.windows.is_empty() {
                    let col = if st.alert(t) { c.warn } else { c.accent };
                    ui.p.fill(rect(r.cx() - 3.0, r.y + 51.0, 6.0, 3.0), 1.5, col);
                }
            }
        }
        _ => {}
    }
}

/// Small loads with a digit after the point, or everything would be 0%.
fn share(v: f32) -> String {
    let p = v * 100.0;
    let s = if p < 9.95 { format!("{p:.1}") } else { format!("{p:.0}") };
    lumo_core::i18n::percent(if lumo_core::i18n::decimal_comma() { s.replace('.', ",") } else { s })
}
fn can_close_exe(exe: &str) -> bool {
    let low = exe.to_ascii_lowercase();
    !low.is_empty() && !low.ends_with("\\smooth.exe") && !low.ends_with("\\explorer.exe") && !low.contains("\\windows\\system32\\")
}

fn top(ui: &mut Ui, mut a: Rect, memory: bool) {
    let (st, c) = (ui.st, ui.c);
    ui.text(if memory { tr("Takes the most memory") } else { tr("Works the hardest") }, a.cut_top(26.0), 12.5, 600, c.dim);
    a.cut_top(6.0);
    for p in st.top.iter().take(TOP) {
        if memory {
            let card = a.cut_top(48.0).inset(0.0, 2.5);
            ui.card(card);
            let mut r = card.inset(11.0, 0.0);
            ui.picture(&IconRef::App(p.exe.clone()), r.cut_left(26.0).center(24.0, 24.0));
            r.cut_left(10.0);
            if can_close_exe(&p.exe) {
                let close_lbl = tr("Close");
                let cw = (ui.p.measure(close_lbl, 11.0, 600) + 18.0).max(48.0);
                let cb = r.cut_right(cw).center(cw, 24.0);
                ui.p.fill(cb, 12.0, c.track);
                ui.center(close_lbl, cb, 11.0, 600, c.dim);
                ui.spot(cb, &format!("{close_lbl} {}", st.app_name(&p.exe)), 12.0, Act::CloseExe(p.exe.clone()));
                r.cut_right(8.0);
            }
            let mb = p.memory / (1024 * 1024);
            let dot_col = if mb >= 200 {
                c.bad
            } else if mb >= 100 {
                c.warn
            } else {
                c.good
            };
            let mem_txt = bytes(p.memory);
            let mw = ui.p.measure(&mem_txt, 12.0, 600) + 4.0;
            ui.right(&mem_txt, r.cut_right(mw), 12.0, 600, c.text);
            r.cut_right(6.0);
            let dot = r.cut_right(10.0);
            ui.p.circle(dot.cx(), dot.cy(), 3.6, dot_col);
            r.cut_right(6.0);
            ui.text(&st.app_name(&p.exe), r, 13.0, 500, c.text);
        } else {
            let mut r = a.cut_top(40.0);
            ui.picture(&IconRef::App(p.exe.clone()), r.cut_left(26.0).center(24.0, 24.0));
            r.cut_left(10.0);
            ui.right(&share(p.cpu), r.cut_right(74.0), 12.5, 600, c.text);
            ui.text(&st.app_name(&p.exe), r, 13.0, 400, c.text);
        }
    }
}

fn draw_crescent_moon(p: &lumo_compose::Painter, cx: f32, cy: f32, r_outer: f32, col: lumo_core::color::Color) {
    // True transparent geometric crescent via outer arc + concave inner arc (NEVER an opaque dark cutout circle!).
    let r_inner = r_outer * 0.80;
    let ox = cx + r_outer * 0.42;
    let oy = cy - r_outer * 0.24;
    // Exact circle-circle intersection points so tips meet in razor-sharp cusps.
    let dx = ox - cx;
    let dy = oy - cy;
    let d = (dx * dx + dy * dy).sqrt().max(1e-4);
    let base_ang = dy.atan2(dx);
    let cos_a = ((r_outer * r_outer + d * d - r_inner * r_inner) / (2.0 * r_outer * d)).clamp(-0.99, 0.99);
    let a = cos_a.acos();
    let cos_b = ((r_inner * r_inner + d * d - r_outer * r_outer) / (2.0 * r_inner * d)).clamp(-0.99, 0.99);
    let b = cos_b.acos();

    let outer_start = base_ang + a;
    let outer_end = base_ang + std::f32::consts::TAU - a;
    let inner_start = (base_ang + std::f32::consts::PI) - b;
    let inner_end = (base_ang + std::f32::consts::PI) + b;

    const N: usize = 24;
    let mut pts = Vec::with_capacity(N * 2 + 2);
    for i in 0..=N {
        let t = i as f32 / N as f32;
        let ang = outer_start + (outer_end - outer_start) * t;
        pts.push((cx + r_outer * ang.cos(), cy + r_outer * ang.sin()));
    }
    for i in 0..=N {
        let t = i as f32 / N as f32;
        let ang = inner_end + (inner_start - inner_end) * t;
        pts.push((ox + r_inner * ang.cos(), oy + r_inner * ang.sin()));
    }
    p.polygon(&pts, col);
}

/// Custom layered vector weather illustration (true geometric crescent moon, sun corona, clouds, raindrops, lightning, snow).
pub fn draw_weather_art_themed(p: &lumo_compose::Painter, r: Rect, sky: lumo_core::feeds::Sky, day: bool, phase: f32, dark: bool) {
    use lumo_core::color::rgb;
    use lumo_core::feeds::Sky::*;
    let s = r.w.min(r.h);
    let (cx, cy) = (r.cx(), r.cy());
    let drift_f = (phase * 0.72).sin() * (s * 0.028);
    let drift_b = (phase * 0.54 + 1.1).sin() * (s * 0.036);
    let draw_cloud = |cx: f32, cy: f32, sc: f32, top: lumo_core::color::Color, bot: lumo_core::color::Color| {
        let base_w = sc * 0.86;
        let base_h = sc * 0.34;
        let br = rect(cx - base_w * 0.5, cy - base_h * 0.15, base_w, base_h);
        p.circle(cx - base_w * 0.22, cy - base_h * 0.12, base_h * 0.58, top);
        p.circle(cx + base_w * 0.04, cy - base_h * 0.38, base_h * 0.72, top);
        p.circle(cx + base_w * 0.27, cy - base_h * 0.06, base_h * 0.46, top.mix(bot, 0.35));
        p.fill_gradient(br, base_h * 0.5, &[(0.0, top), (1.0, bot)], false);
    };
    let draw_sun = |sx: f32, sy: f32, sr: f32, pulse: f32| {
        p.circle(sx, sy, sr * (1.52 + pulse * 0.12), rgb(0xFBBF24).alpha(0.14 + pulse * 0.05));
        p.circle(sx, sy, sr * (1.22 + pulse * 0.06), rgb(0xF59E0B).alpha(0.28 + pulse * 0.06));
        p.circle(sx, sy, sr, rgb(0xFDE047));
        p.circle(sx - sr * 0.18, sy - sr * 0.22, sr * 0.65, rgb(0xFEF9C3).alpha(0.45));
    };
    let pulse = (phase * 1.6).sin() * 0.5 + 0.5;
    match sky {
        Clear => {
            if day {
                draw_sun(cx, cy, s * 0.27, pulse);
            } else {
                let float_y = (phase * 1.35).sin() * (s * 0.025);
                let my = cy + float_y;
                let (halo, moon_col, spark_col) = if dark {
                    (rgb(0x93C5FD), rgb(0xF1F5F9), rgb(0xF8FAFC))
                } else {
                    (rgb(0x6366F1), rgb(0x4338CA), rgb(0x6366F1))
                };
                p.circle(cx - s * 0.02, my, s * (0.40 + pulse * 0.04), halo.alpha(0.08 + pulse * 0.03));
                p.circle(cx - s * 0.02, my, s * (0.31 + pulse * 0.025), halo.alpha(0.14 + pulse * 0.04));
                draw_crescent_moon(p, cx, my, s * 0.255, moon_col);
                // Subtle drifting star sparkles beside the crescent
                for (dx, dy, sr, sp) in [(0.24, -0.22, 0.022, 2.2), (0.31, 0.06, 0.017, 3.1), (-0.28, -0.24, 0.016, 1.7)] {
                    let tw = ((phase * sp + dx * 19.0).sin() * 0.5 + 0.5).clamp(0.15, 1.0);
                    p.circle(cx + s * dx, cy + s * dy, (s * sr).max(1.2), spark_col.alpha(0.30 + tw * 0.60));
                }
            }
        }
        Partly => {
            if day {
                draw_sun(cx + s * 0.18, cy - s * 0.16, s * 0.19, pulse);
            } else {
                let my = cy - s * 0.16 + (phase * 1.2).sin() * (s * 0.018);
                let (halo, moon_col) = if dark { (rgb(0x93C5FD), rgb(0xE2E8F0)) } else { (rgb(0x6366F1), rgb(0x4F46E5)) };
                p.circle(cx + s * 0.18, my, s * 0.22, halo.alpha(0.14));
                draw_crescent_moon(p, cx + s * 0.18, my, s * 0.16, moon_col);
            }
            draw_cloud(cx - s * 0.04 + drift_f, cy + s * 0.09, s * 0.88, rgb(0xF8FAFC), rgb(0xCBD5E1));
        }
        Cloudy | Fog => {
            draw_cloud(cx + s * 0.12 + drift_b, cy - s * 0.10, s * 0.68, rgb(0xCBD5E1), rgb(0x64748B));
            draw_cloud(cx - s * 0.06 + drift_f, cy + s * 0.06, s * 0.88, rgb(0xE2E8F0), rgb(0x94A3B8));
        }
        Rain => {
            draw_cloud(cx + s * 0.14 + drift_b, cy - s * 0.16, s * 0.62, rgb(0xCBD5E1), rgb(0x64748B));
            draw_cloud(cx - s * 0.04 + drift_f, cy - s * 0.02, s * 0.86, rgb(0xE2E8F0), rgb(0x94A3B8));
            for (i, (dx, dy)) in [(-0.22, 0.30), (0.04, 0.36), (0.28, 0.28)].into_iter().enumerate() {
                let drop_p = if phase == 0.0 { 0.0 } else { (phase * 1.45 + i as f32 * 0.34).fract() };
                let rx = cx + s * dx - drop_p * s * 0.04;
                let ry = cy + s * dy + drop_p * s * 0.13;
                let alpha = if phase == 0.0 { 1.0 } else { (1.0 - drop_p * 0.65).clamp(0.25, 1.0) };
                let rw = (s * 0.095).max(3.5);
                let rh = (s * 0.175).max(6.0);
                p.fill_gradient(rect(rx - rw * 0.5, ry - rh * 0.5, rw, rh), rw * 0.5, &[(0.0, rgb(0x7DD3FC).alpha(alpha)), (1.0, rgb(0x38BDF8).alpha(alpha))], false);
                p.circle(rx - rw * 0.16, ry - rh * 0.16, rw * 0.18, rgb(0xFFFFFF).alpha(0.65 * alpha));
            }
        }
        Snow => {
            draw_cloud(cx + drift_f, cy - s * 0.06, s * 0.86, rgb(0xF1F5F9), rgb(0x94A3B8));
            for (i, (dx, dy)) in [(-0.22, 0.28), (0.02, 0.35), (0.24, 0.26), (-0.08, 0.21)].into_iter().enumerate() {
                let fall = if phase == 0.0 { 0.0 } else { (phase * 0.55 + i as f32 * 0.27).fract() };
                let sway = if phase == 0.0 { 0.0 } else { (phase * 2.1 + i as f32 * 1.7).sin() * s * 0.04 };
                let alpha = if phase == 0.0 { 0.92 } else { (1.0 - fall * 0.55) * 0.92 };
                p.circle(cx + s * dx + sway, cy + s * dy + fall * s * 0.16, (s * 0.055).max(2.0), rgb(0xFFFFFF).alpha(alpha));
            }
        }
        Storm => {
            draw_cloud(cx + s * 0.10 + drift_b, cy - s * 0.16, s * 0.62, rgb(0x94A3B8), rgb(0x475569));
            draw_cloud(cx - s * 0.04 + drift_f, cy - s * 0.02, s * 0.86, rgb(0xCBD5E1), rgb(0x64748B));
            let flash = if phase == 0.0 { 1.0 } else {
                let m = (phase * 0.85).fract();
                if m < 0.10 { 1.0 } else if m < 0.18 { 0.55 } else { 0.85 }
            };
            // Crisp zigzag lightning bolt polygon!
            let bolt = [
                (cx + s * 0.03, cy + s * 0.12),
                (cx - s * 0.07, cy + s * 0.29),
                (cx + s * 0.01, cy + s * 0.29),
                (cx - s * 0.05, cy + s * 0.45),
                (cx + s * 0.09, cy + s * 0.24),
                (cx + s * 0.01, cy + s * 0.24),
            ];
            p.polygon(&bolt, rgb(0xFDE047).alpha(flash));
            p.circle(cx - s * 0.24, cy + s * 0.33, (s * 0.045).max(2.0), rgb(0x38BDF8));
            p.circle(cx + s * 0.24, cy + s * 0.30, (s * 0.045).max(2.0), rgb(0x38BDF8));
        }
    }
}

/// Atmospheric sky palette matching `sky`, `day`, and active theme (`dark` obsidian vs light porcelain).
#[allow(clippy::too_many_arguments)]
pub fn sky_backdrop_themed(
    p: &mut lumo_compose::Painter,
    r: Rect,
    rad: f32,
    sky: lumo_core::feeds::Sky,
    day: bool,
    dark: bool,
    base: lumo_core::color::Color,
    phase: f32,
) {
    use lumo_core::color::rgb;
    use lumo_core::feeds::Sky::*;
    let top_tint = if dark {
        match (sky, day) {
            (Clear, true) => rgb(0x1E3A5F),
            (Clear, false) => rgb(0x1F204D),
            (Partly, true) => rgb(0x283E58),
            (Partly, false) => rgb(0x232944),
            (Cloudy | Fog, _) => rgb(0x2B3748),
            (Rain, _) => rgb(0x24364A),
            (Snow, _) => rgb(0x314154),
            (Storm, _) => rgb(0x2A1F42),
        }
    } else {
        match (sky, day) {
            (Clear, true) => rgb(0xDBEAFE),
            (Clear, false) => rgb(0xE0E7FF),
            (Partly, true) => rgb(0xE0F2FE),
            (Partly, false) => rgb(0xE2E8F0),
            (Cloudy | Fog, _) => rgb(0xE2E8F0),
            (Rain, _) => rgb(0xCFE4F5),
            (Snow, _) => rgb(0xE8F1FA),
            (Storm, _) => rgb(0xDDD6FE),
        }
    };
    let mid = top_tint.mix(base, if dark { 0.62 } else { 0.56 });
    p.fill_gradient(r, rad, &[(0.0, top_tint), (0.52, mid), (1.0, base)], false);
    if matches!(sky, Storm) && phase > 0.0 {
        let m = (phase * 0.85).fract();
        if m < 0.07 {
            p.fill(r, rad, rgb(0xE0F2FE).alpha((0.07 - m) * if dark { 1.4 } else { 0.9 }));
        }
    }
    p.clip(r);
    match sky {
        Rain | Storm => {
            let streak = (if dark { rgb(0xFFFFFF) } else { rgb(0x334155) }).alpha(if dark { 0.085 } else { 0.07 });
            for i in 0..16 {
                let speed = 0.42 + (i % 4) as f32 * 0.09;
                let fx = (((i * 73) % 100) as f32 / 100.0 - phase * 0.08).rem_euclid(1.0);
                let fy = (((i * 41) % 100) as f32 / 100.0 + phase * speed).rem_euclid(1.0);
                let x = r.x + fx * r.w;
                let y = r.y + fy * r.h - 14.0;
                p.line((x, y), (x - 6.0, y + 22.0), 1.1, streak);
            }
        }
        Snow => {
            for i in 0..20 {
                let speed = 0.09 + (i % 3) as f32 * 0.04;
                let fx = (((i * 67 + 11) % 98) as f32 / 100.0 + (phase * 0.9 + i as f32).sin() * 0.025).clamp(0.0, 1.0);
                let fy = (((i * 37 + 5) % 96) as f32 / 100.0 + phase * speed).rem_euclid(1.0);
                let col = if dark { rgb(0xFFFFFF) } else { rgb(0x64748B) };
                let flake = col.alpha((if dark { 0.14 } else { 0.11 }) + (i % 3) as f32 * 0.05);
                p.circle(r.x + fx * r.w, r.y + fy * r.h, if i % 3 == 0 { 2.1 } else { 1.3 }, flake);
            }
        }
        Clear if !day => {
            let star_base = if dark { rgb(0xE2E8F0) } else { rgb(0x4F46E5) };
            for i in 0..18 {
                let fx = ((i * 59 + 17) % 96) as f32 / 100.0;
                let fy = ((i * 29 + 7) % 62) as f32 / 100.0;
                let tw = if phase == 0.0 {
                    if dark { 0.24 } else { 0.14 }
                } else {
                    let s = (phase * (1.1 + (i % 5) as f32 * 0.35) + i as f32 * 1.9).sin() * 0.5 + 0.5;
                    if dark { 0.12 + 0.38 * s } else { 0.08 + 0.22 * s }
                };
                p.circle(r.x + fx * r.w, r.y + fy * r.h, if i % 4 == 0 { 1.65 } else { 1.05 }, star_base.alpha(tw));
            }
            if phase > 0.0 && dark {
                let cycle = (phase * 0.22).fract();
                if cycle < 0.14 {
                    let t = cycle / 0.14;
                    let sx = r.x + r.w * (0.18 + t * 0.38);
                    let sy = r.y + r.h * (0.09 + t * 0.14);
                    let alpha = (1.0 - (t - 0.35).abs() * 2.2).clamp(0.0, 1.0) * 0.55;
                    p.line((sx - 28.0, sy - 10.0), (sx, sy), 1.4, rgb(0xF8FAFC).alpha(alpha));
                    p.circle(sx, sy, 1.8, rgb(0xFFFFFF).alpha(alpha * 1.2));
                }
            }
        }
        _ => {}
    }
    p.unclip();
}

fn weather(ui: &mut Ui, _a: Rect) {
    use lumo_core::color::rgb;
    let (st, c) = (ui.st, ui.c);
    let full = ui.p.area();
    let rad = c.panel_radius.max(22.0);
    let dark = (c.text.r + c.text.g + c.text.b) > 1.5;
    let sky_now = st
        .weather
        .as_ref()
        .map(|w| (w.sky, w.day))
        .or_else(|| st.current_weather.as_ref().map(|cw| (cw.sky, cw.day)))
        .unwrap_or((lumo_core::feeds::Sky::Partly, true));
    let phase = st.weather_anim_t;
    sky_backdrop_themed(ui.p, full, rad, sky_now.0, sky_now.1, dark, c.solid, phase);
    ui.p.stroke(full, rad, 1.0, c.line);

    let chip_bg = if dark { rgb(0xFFFFFF).alpha(0.065) } else { rgb(0xFFFFFF).alpha(0.68) };
    let chip_on = if dark { rgb(0xFFFFFF).alpha(0.14) } else { rgb(0xFFFFFF).alpha(0.92) };
    let card_bg = if dark { rgb(0xFFFFFF).alpha(0.05) } else { rgb(0xFFFFFF).alpha(0.62) };
    let card_line = if dark { rgb(0xFFFFFF).alpha(0.075) } else { c.line };

    let mut a = full.inset(20.0, 18.0);
    let Some(w) = &st.weather else {
        let mut head = a.cut_top(34.0);
        if st.can_go_back() {
            let back = head.cut_left(30.0).center(28.0, 28.0);
            ui.p.circle(back.cx(), back.cy(), 14.0, chip_bg);
            ui.p.icon(g::LEFT, back, 14.0, c.text);
            ui.spot(back, tr("Back"), 14.0, Act::PanelBack);
            head.cut_left(8.0);
        }
        let ref_r = head.cut_right(32.0).center(30.0, 30.0);
        ui.p.circle(ref_r.cx(), ref_r.cy(), 15.0, chip_bg);
        ui.p.icon(g::REFRESH, ref_r, 14.5, c.text);
        ui.spot(ref_r, tr("Refresh"), 15.0, Act::RefreshWeather);
        ui.enter_heading("weather:hdr:title", tr("Weather"), head, 18.0, 700, c.text, lumo_compose::Align::Left);
        a.cut_top(18.0);
        ui.empty(rect(a.x, a.y, a.w, (a.h - 46.0).max(80.0)), g::SKY_PARTLY, tr("Loading forecast…"), tr("Detecting your location automatically"));
        ui.button(a.cut_bottom(36.0), Some(g::REFRESH), tr("Refresh"), Kind::Normal, Act::RefreshWeather);
        return;
    };

    let town = st
        .cfg
        .weather
        .town
        .as_ref()
        .map(|t| t.name.as_str())
        .or_else(|| st.current_weather.as_ref().map(|cw| cw.town.as_str()))
        .unwrap_or("Local");

    // Top bar: Back pill + City name on left, `•••` menu pill on right.
    let mut top = a.cut_top(30.0);
    if st.can_go_back() {
        let back = top.cut_left(28.0).center(26.0, 26.0);
        ui.p.circle(back.cx(), back.cy(), 13.0, chip_bg);
        ui.p.icon(g::LEFT, back, 13.0, c.text);
        ui.spot(back, tr("Back"), 13.0, Act::PanelBack);
        top.cut_left(8.0);
    }
    let more_r = top.cut_right(30.0).center(28.0, 28.0);
    ui.p.circle(more_r.cx(), more_r.cy(), 14.0, if st.weather_menu { chip_on } else { chip_bg });
    ui.p.icon(g::MORE, more_r, 14.5, c.text);
    ui.spot(more_r, tr("More"), 14.0, Act::WeatherMenuToggle);
    ui.enter_text_line("weather:hdr:town", town, top, 16.5, 700, c.text, lumo_compose::Align::Left, 1);

    // Optional compact `•••` action pills (Refresh, °C ↔ °F, Change city)
    if st.weather_menu {
        a.cut_top(8.0);
        let opts = a.cut_top(34.0).columns(3, 8.0);
        let unit_lbl = if st.cfg.weather.units == lumo_core::config::Units::Celsius { "°C → °F" } else { "°F → °C" };
        for (r, (icon, lbl, act)) in opts.into_iter().zip([
            (g::REFRESH, tr("Refresh"), Act::RefreshWeather),
            (g::SUN, unit_lbl, Act::WeatherToggleUnits),
            (g::SEARCH, tr("Change city"), Act::Open(What::Settings(Page::Feeds))),
        ]) {
            ui.p.fill(r, 11.0, chip_bg);
            ui.p.stroke(r, 11.0, 1.0, card_line);
            let mut inner = r.inset(8.0, 0.0);
            ui.p.icon(icon, inner.cut_left(15.0), 12.5, c.text);
            inner.cut_left(4.0);
            ui.text(&super::ai::fit_line(ui, lbl, inner.w, 11.0, 600), inner, 11.0, 600, c.text);
            ui.spot(r, lbl, 11.0, act);
        }
        a.cut_top(8.0);
    }

    // Hero: huge 54px tabular temp + condition on left, animated custom weather art on right.
    a.cut_top(6.0);
    let mut hero = a.cut_top(108.0);
    let art_r = hero.cut_right(128.0).center(120.0, 104.0);
    draw_weather_art_themed(ui.p, art_r, w.sky, w.day, phase, dark);
    hero.cut_right(8.0);
    let temp_str = degrees(st, w.temp);
    ui.enter_heading("weather:hdr:temp", &temp_str, hero.cut_top(64.0), 54.0, 700, c.text, lumo_compose::Align::Left);
    hero.cut_top(2.0);
    ui.enter_text_line("weather:hdr:sky", sky_name(w.sky), hero.cut_top(22.0), 15.5, 700, c.text, lumo_compose::Align::Left, 1);
    let hi_lo = w.days.first().map(|d| format!("H {}  ·  L {}", degrees(st, d.2), degrees(st, d.1))).unwrap_or_default();
    if !hi_lo.is_empty() {
        ui.enter_text_line("weather:hdr:sub", &hi_lo, hero.cut_top(18.0), 11.8, 500, c.dim, lumo_compose::Align::Left, 1);
    }

    // Sculpted 3-pill Bento telemetry row: Feels like | Wind | Humidity
    a.cut_top(12.0);
    let stats_row = a.cut_top(52.0).columns(3, 8.0);
    let metrics = [
        (tr("Feels like"), degrees(st, w.feels)),
        (tr("Wind"), format!("{:.0} {}", w.wind, tr("km/h"))),
        (tr("Humidity"), lumo_core::i18n::percent(w.humidity.round())),
    ];
    for (cell, (label, val)) in stats_row.into_iter().zip(metrics) {
        ui.p.fill(cell, 12.0, card_bg);
        ui.p.stroke(cell, 12.0, 1.0, card_line);
        let mut inner = cell.inset(11.0, 7.0);
        ui.text(label, inner.cut_top(15.0), 10.6, 500, c.dim);
        ui.text(&super::ai::fit_line(ui, &val, inner.w, 14.2, 700), inner, 14.2, 700, c.text);
    }

    // Sculpted 4-Day Forecast Bento Card
    a.cut_top(12.0);
    let fcard = a.cut_top(164.0);
    ui.p.fill(fcard, c.card_radius.max(16.0), card_bg);
    ui.p.stroke(fcard, c.card_radius.max(16.0), 1.0, card_line);

    let days4: Vec<_> = w.days.iter().take(4).collect();
    let (lo_all, hi_all) = days4.iter().fold((f32::MAX, f32::MIN), |m, d| (m.0.min(d.1), m.1.max(d.2)));
    let span_all = (hi_all - lo_all).max(1.0);
    let reveal_all = st.weather_reveal.value(std::time::Instant::now()).clamp(0.0, 1.15);
    let cols = fcard.inset(10.0, 12.0).columns(4, 6.0);
    let day_labels = [tr("Today"), tr("Tomorrow"), tr("In 2 days"), tr("In 3 days")];
    let track_bg = if dark { rgb(0xFFFFFF).alpha(0.09) } else { rgb(0x0F172A).alpha(0.08) };
    let bar_stops = if dark {
        [(0.0, rgb(0xFBBF24)), (0.5, rgb(0x34D399)), (1.0, rgb(0x38BDF8))]
    } else {
        [(0.0, rgb(0xF59E0B)), (0.5, rgb(0x10B981)), (1.0, rgb(0x0EA5E9))]
    };
    for (idx, (col, d)) in cols.into_iter().zip(days4.iter()).enumerate() {
        let mut cr = col;
        let lbl = day_labels.get(idx).copied().unwrap_or(tr("Today"));
        ui.center(&super::ai::fit_line(ui, lbl, cr.w, 11.4, if idx == 0 { 700 } else { 500 }), cr.cut_top(18.0), 11.4, if idx == 0 { 700 } else { 500 }, if idx == 0 { c.text } else { c.dim });
        cr.cut_top(4.0);
        let mini_r = cr.cut_top(38.0).center(42.0, 34.0);
        draw_weather_art_themed(ui.p, mini_r, d.3, true, phase + idx as f32 * 0.9, dark);
        cr.cut_top(8.0);
        let bar_area = cr.cut_top(68.0);
        let bar_h = bar_area.h - 4.0;
        let bar_x = bar_area.x + bar_area.w * 0.22;
        let bar_w = 9.0;
        let track = rect(bar_x, bar_area.y + 2.0, bar_w, bar_h);
        ui.p.fill(track, bar_w * 0.5, track_bg);
        let top_frac = ((hi_all - d.2) / span_all).clamp(0.0, 0.78);
        let bot_frac = ((hi_all - d.1) / span_all).clamp(top_frac + 0.22, 1.0);
        let full_fy = track.y + bar_h * top_frac;
        let full_fh = (bar_h * (bot_frac - top_frac)).max(16.0);
        let stagger = ((reveal_all - idx as f32 * 0.08) / 0.76).clamp(0.08, 1.0);
        let fh = (full_fh * stagger).max(8.0);
        let fy = (full_fy + full_fh) - fh;
        ui.p.fill_gradient(rect(track.x, fy, bar_w, fh), bar_w * 0.5, &bar_stops, false);
        let tx = track.right() + 8.0;
        let tw = (bar_area.right() - tx).max(24.0);
        ui.text(&degrees(st, d.2), rect(tx, full_fy - 4.0, tw, 18.0), 13.0, 700, c.text);
        ui.text(&degrees(st, d.1), rect(tx, (full_fy + full_fh - 15.0).max(full_fy + 15.0), tw, 16.0), 11.4, 500, c.dim);
    }
}
fn sky_name(s: lumo_core::feeds::Sky) -> &'static str {
    use lumo_core::feeds::Sky::*;
    match s {
        Clear => tr("Clear"),
        Partly => tr("Partly cloudy"),
        Cloudy => tr("Cloudy"),
        Fog => tr("Fog"),
        Rain => tr("Rain"),
        Snow => tr("Snow"),
        Storm => tr("Storm"),
    }
}

/// What a limit is on, in words.
pub fn window_name(w: &Window) -> String {
    match w.length / DAY {
        _ if !w.label.is_empty() => &w.label,
        _ if w.length == 0 => tr("Limit"),
        0 | 1 => tr("Session"),
        2..=10 => tr("Week"),
        _ => tr("Month"),
    }
    .to_string()
}
/// The accounts of the panel.
fn plans(st: &State) -> impl Iterator<Item = &Plan> {
    st.accounts
        .iter()
        .zip(seats(&st.cfg.ai, &st.accounts))
        .filter(|(p, seat)| *seat != Seat::Hidden && (!p.id.eq_ignore_ascii_case("antigravity") || st.cfg.ai.antigravity))
        .map(|(p, _)| p)
}

enum AiEntry<'a> {
    Plan(&'a Plan, Option<&'a lumo_platform::agents::AgentActivity>),
    StatusOnly(&'a lumo_platform::agents::AgentActivity),
}

fn agent_enabled(ai: &lumo_core::config::Ai, provider: lumo_platform::agents::Provider) -> bool {
    use lumo_platform::agents::Provider;
    match provider {
        Provider::Antigravity => ai.antigravity,
        Provider::Claude => ai.claude,
        Provider::Codex => ai.codex,
        Provider::T3Code => ai.t3,
    }
}

fn find_agent<'a>(st: &'a State, p: &Plan) -> Option<&'a lumo_platform::agents::AgentActivity> {
    st.ai_status.agents.iter().find(|a| {
        a.id.eq_ignore_ascii_case(&p.id)
            || a.name.eq_ignore_ascii_case(&p.name)
            || a.name.eq_ignore_ascii_case(&p.maker)
    })
}

fn ai_entries(st: &State) -> Vec<AiEntry<'_>> {
    let mut out = Vec::new();
    let mut covered: Vec<String> = Vec::new();
    for p in plans(st) {
        let act = find_agent(st, p);
        if let Some(a) = act {
            covered.push(a.id.to_ascii_lowercase());
        }
        covered.push(p.id.to_ascii_lowercase());
        out.push(AiEntry::Plan(p, act));
    }
    for a in &st.ai_status.agents {
        if !agent_enabled(&st.cfg.ai, a.provider) {
            continue;
        }
        if !(a.installed || a.running || a.working) {
            continue;
        }
        if covered.iter().any(|id| id.eq_ignore_ascii_case(&a.id)) {
            continue;
        }
        if st.cfg.ai.accounts.get(&a.id).copied() == Some(Seat::Hidden) {
            continue;
        }
        out.push(AiEntry::StatusOnly(a));
    }
    out
}

fn provider_glyph(id: &str, name: &str) -> char {
    let low = format!("{} {}", id.to_ascii_lowercase(), name.to_ascii_lowercase());
    if low.contains("antigravity") {
        g::SPARKLE
    } else if low.contains("codex") {
        g::CODE
    } else if low.contains("t3") {
        g::TERMINAL
    } else {
        g::BOLT
    }
}

const HEAD: f32 = 30.0;
const LIMIT: f32 = 46.0;
const LINE: f32 = 20.0;
/// The worst that is about to happen to an account.
fn trouble(p: &Plan, now: i64) -> Option<String> {
    let soon = p.windows.iter().filter(|w| w.used < 99.5).filter_map(|w| Some((w.runs_out(now)?, w)));
    soon.min_by_key(|s| s.0).map(|(s, w)| format!("{}: {}", window_name(w), tr("at this pace runs out in {}").replace("{}", &span(s))))
}
fn plan_height(p: &Plan, now: i64) -> f32 {
    let lines = trouble(p, now).is_some() as u8 + (p.spare > 0) as u8;
    26.0 + HEAD + p.windows.len() as f32 * LIMIT + lines as f32 * LINE + 10.0
}
fn entry_height(e: &AiEntry<'_>, now: i64) -> f32 {
    match e {
        AiEntry::Plan(p, _) => plan_height(p, now),
        AiEntry::StatusOnly(a) => 26.0 + HEAD + if a.working { 36.0 } else { 20.0 } + 10.0,
    }
}
fn ai_entries_height(entries: &[AiEntry<'_>], now: i64) -> f32 {
    entries.iter().map(|e| entry_height(e, now)).sum()
}

fn draw_ai_status_pill(ui: &mut Ui, h: &mut Rect, id: &str, agent: Option<&lumo_platform::agents::AgentActivity>, seen: i64, now: i64) {
    let c = ui.c;
    if let Some(a) = agent.filter(|a| a.working) {
        let lbl = if a.active_count > 1 {
            format!("{} · {}", tr("Working"), a.active_count)
        } else {
            tr("Working").to_string()
        };
        let pw = (ui.p.measure(&lbl, 11.0, 700).ceil() + 26.0).min(h.w * 0.52);
        let pill = h.cut_right(pw).center(pw, 22.0);
        ui.p.fill(pill, 11.0, c.accent.alpha(0.18));
        ui.p.stroke(pill, 11.0, 1.0, c.accent.alpha(0.36));
        let dot = rect(pill.x + 7.0, pill.cy() - 4.0, 8.0, 8.0);
        ui.out.sprites.push(Sprite {
            key: format!("ai:workdot:{id}"),
            r: dot,
            draw: Drawn::PulseDot { col: c.accent },
            magnify: false,
            delay_ms: 0,
        });
        ui.text(&lbl, rect(pill.x + 18.0, pill.y, (pill.w - 22.0).max(20.0), pill.h), 11.0, 700, c.accent);
        h.cut_right(6.0);
    } else if agent.is_some_and(|a| a.running) {
        let lbl = tr("Ready");
        let pw = (ui.p.measure(lbl, 11.0, 600).ceil() + 22.0).min(h.w * 0.42);
        let pill = h.cut_right(pw).center(pw, 21.0);
        ui.p.fill(pill, 10.5, c.track);
        ui.p.circle(pill.x + 9.0, pill.cy(), 3.0, c.good);
        ui.text(lbl, rect(pill.x + 16.0, pill.y, (pill.w - 20.0).max(16.0), pill.h), 11.0, 600, c.dim);
        h.cut_right(6.0);
    } else if seen > 0 && now - seen > 1800 {
        let old = tr("Last seen {} ago").replace("{}", &span(now - seen));
        let w = ui.p.measure(&old, 11.5, 400) + 4.0;
        ui.right(&old, h.cut_right(w.min(h.w * 0.55)), 11.5, 400, c.faint);
        h.cut_right(6.0);
    }
}

fn draw_ai_badge(ui: &Ui, h: &mut Rect, id: &str, maker: &str, working: bool) {
    let (st, c) = (ui.st, ui.c);
    let app = st
        .apps
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(maker))
        .or_else(|| st.apps.iter().find(|a| a.name.to_ascii_lowercase().starts_with(&maker.to_ascii_lowercase())));
    let icon = h.cut_left(24.0).center(24.0, 24.0);
    match app {
        Some(a) => ui.picture(&IconRef::App(a.id.clone()), icon),
        None => {
            ui.p.fill(icon, 7.0, if working { c.accent.alpha(0.20) } else { c.track });
            ui.p.icon(provider_glyph(id, maker), icon, 13.5, if working { c.accent } else { c.text });
        }
    }
    h.cut_left(9.0);
}

fn limits(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let gear = rect(a.right() - 26.0, a.y - 3.0, 30.0, 30.0);
    let what = if st.cfg.ai.count == Count::Left { tr("what is left") } else { tr("what is used") };
    let w = ui.p.measure(tr("AI limits"), 15.0, 700) + 9.0;
    ui.text(what, rect(a.x + w, a.y + 1.0, (a.w - w - 34.0).max(20.0), 24.0), 12.5, 400, ui.c.faint);
    title(ui, &mut a, tr("AI limits"), "");
    ui.icon_button(gear, g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::Ai)));
    a.cut_top(4.0);
    let entries = ai_entries(st);
    if entries.is_empty() {
        let foot = a.cut_bottom(36.0);
        ui.empty(a, g::SPARKLE, tr("No numbers yet"), tr("Choose where they should come from"));
        ui.button(foot, None, tr("Choose sources"), Kind::Normal, Act::Open(What::Settings(Page::Ai)));
        return;
    }
    let total_h = ai_entries_height(&entries, utc(st));
    ui.out.body = Some((a, total_h));
}

fn plan_card(ui: &mut Ui, r: Rect, p: &Plan, agent: Option<&lumo_platform::agents::AgentActivity>) {
    let (st, c, now) = (ui.st, ui.c, utc(ui.st));
    let is_working = agent.is_some_and(|a| a.working);
    ui.card(r);
    if is_working {
        ui.p.stroke(r, c.card_radius, 1.0, c.accent.alpha(0.35));
    }
    let mut q = r.inset(15.0, 13.0);
    let mut h = q.cut_top(HEAD).inset(0.0, 1.0);
    h.h = 24.0;
    draw_ai_badge(ui, &mut h, &p.id, &p.maker, is_working);
    draw_ai_status_pill(ui, &mut h, &p.id, agent, p.seen, now);

    let w = ui.p.measure(&p.name, 14.0, 700).min(h.w) + 7.0;
    ui.text(&p.name, h.cut_left(w), 14.0, 700, c.text);
    if p.name != p.maker && h.w > 24.0 {
        ui.text(&p.maker, h, 12.0, 400, c.faint);
    }
    for (idx, w) in p.windows.iter().enumerate() {
        let mut l = q.cut_top(LIMIT);
        let w = w.current(now);
        let v = w.used / 100.0;
        let shown = st.cfg.ai.shown(v);
        let mut t = l.cut_top(20.0);
        ui.right(&percent(shown), t.cut_right(44.0), 13.0, 700, if v > 0.8 { load_color(&c, v) } else { c.text });
        let left = w.resets_at - now;
        let when = match left {
            _ if w.resets_at == 0 => String::new(),
            1.. => tr("resets in {}").replace("{}", &span(left)),
            _ => tr("just reset").into(),
        };
        let long = ui.p.measure(&when, 12.0, 400) + 6.0;
        ui.right(&when, t.cut_right(long), 12.0, 400, c.faint);
        ui.text(&window_name(&w), t, 13.0, 500, c.dim);
        // Material 3 Expressive GPU wavy progress bar: waves smoothly ONLY while this agent is working!
        let bar = rect(l.x, l.y + 4.0, l.w, 13.0);
        ui.wavy_progress(
            format!("ai:wave:{}:{idx}", p.id),
            bar,
            shown.min(1.0),
            load_color(&c, v),
            load_track(&c, v),
            is_working,
        );
        // Pace notch marking where even usage would sit right now.
        if let Some(g) = w.gone(now) {
            let x = bar.x + bar.w * st.cfg.ai.shown(g);
            ui.p.fill(rect(x.clamp(bar.x + 1.0, bar.right() - 3.0), bar.cy() - 5.5, 2.0, 11.0), 1.0, c.text.alpha(0.55));
        }
    }
    if let Some(t) = trouble(p, now) {
        ui.text(&t, q.cut_top(LINE), 12.0, 400, c.warn);
    }
    if p.spare > 0 {
        ui.text(&plural(p.spare as u64, "reset left to use", "resets left to use"), q.cut_top(LINE), 12.0, 400, c.dim);
    }
}

fn agent_status_card(ui: &mut Ui, r: Rect, a: &lumo_platform::agents::AgentActivity) {
    let (c, now) = (ui.c, utc(ui.st));
    ui.card(r);
    if a.working {
        ui.p.stroke(r, c.card_radius, 1.0, c.accent.alpha(0.35));
    }
    let mut q = r.inset(15.0, 13.0);
    let mut h = q.cut_top(HEAD).inset(0.0, 1.0);
    h.h = 24.0;
    draw_ai_badge(ui, &mut h, &a.id, &a.name, a.working);
    draw_ai_status_pill(ui, &mut h, &a.id, Some(a), a.last_active, now);
    ui.text(&a.name, h, 14.0, 700, c.text);

    if a.working {
        ui.text(tr("Active session on this PC"), q.cut_top(18.0), 12.0, 500, c.dim);
        let bar = rect(q.x, q.y + 4.0, q.w, 15.0);
        ui.wavy_progress(format!("ai:live:{}", a.id), bar, -1.0, c.accent, c.track, true);
    } else {
        let sub = if a.running { tr("Running on this PC") } else { tr("Detected on this PC") };
        ui.text(sub, q.cut_top(18.0), 12.0, 500, c.dim);
    }
}

fn github(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let user = &st.cfg.feeds.github;
    title(ui, &mut a, "GitHub", user);
    if user.is_empty() || st.github.is_empty() {
        ui.empty(rect(a.x, a.y, a.w, a.h - 46.0), g::CODE, if user.is_empty() { tr("Whose contributions?") } else { tr("Nothing to show yet") }, tr("Enter a user name in settings"));
        ui.button(a.cut_bottom(36.0), None, tr("Open settings"), Kind::Normal, Act::Open(What::Settings(Page::Feeds)));
        return;
    }
    let today = st.today();
    let sum = |n: i64| st.github.iter().filter(|d| d.0 > today.add(-n) && d.0 <= today).map(|d| d.2 as u64).sum::<u64>();
    let row = a.cut_top(56.0).columns(3, 8.0);
    for (r, (l, v)) in row.into_iter().zip([(tr("Today"), sum(1)), (tr("Week"), sum(7)), (tr("Streak"), streak(st, today))]) {
        ui.card(r);
        ui.text(&v.to_string(), rect(r.x + 13.0, r.y + 7.0, r.w - 20.0, 24.0), 18.0, 600, c.text);
        ui.text(l, rect(r.x + 13.0, r.y + 31.0, r.w - 20.0, 16.0), 11.5, 400, c.dim);
    }
    a.cut_top(12.0);
    let weeks = 24;
    let first = today.week_start(st.cfg.general.week_starts_monday).add(-(weeks - 1) * 7);
    let cell = (a.w + 3.0) / weeks as f32;
    for d in &st.github {
        let n = d.0.days() - first.days();
        if n >= 0 && d.0 <= today {
            ui.p.fill(rect(a.x + (n / 7) as f32 * cell, a.y + (n % 7) as f32 * cell, cell - 3.0, cell - 3.0), 3.4, level_color(&c, d.1));
        }
    }
    let area = rect(a.x, a.y, a.w, 7.0 * cell);
    ui.spot(area, tr("Open profile"), 6.0, Act::Url(format!("https://github.com/{user}"))).glow = None;
}
fn streak(st: &State, today: Date) -> u64 {
    let n = |d: Date| st.github.iter().find(|x| x.0 == d).map_or(0, |x| x.2);
    // Today does not break the streak until it is over.
    let start = if n(today) > 0 { 0 } else { 1 };
    (start..400i64).take_while(|i| n(today.add(-i)) > 0).count() as u64
}

fn screen(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let today = st.today();
    let day = today.add(st.screen_day);
    let mut h = a.cut_top(34.0);
    a.cut_top(6.0);
    if st.screen_day < 0 {
        ui.icon_button(h.cut_right(30.0).center(28.0, 28.0), g::RIGHT, tr("Next day"), Act::ScreenDay(st.screen_day + 1));
    } else {
        h.cut_right(30.0);
    }
    ui.icon_button(h.cut_right(30.0).center(28.0, 28.0), g::LEFT, tr("Previous day"), Act::ScreenDay(st.screen_day - 1));
    let name = match st.screen_day {
        0 => tr("Today").to_string(),
        -1 => tr("Yesterday").to_string(),
        _ => lumo_core::i18n::long_date(day),
    };
    ui.text(tr("Screen time"), h, 15.0, 600, c.text);
    let mut t = a.cut_top(60.0);
    ui.text(&span(st.screen.total(day)), rect(t.x, t.y, t.w, 34.0), 28.0, 600, c.text);
    ui.text(&name, rect(t.x, t.y + 35.0, t.w, 18.0), 12.5, 400, c.dim);
    t = a.cut_top(118.0);
    a.cut_top(8.0);
    let first = day.week_start(st.cfg.general.week_starts_monday);
    let week: Vec<_> = (0..7).map(|i| first.add(i)).collect();
    let max = week.iter().map(|d| st.screen.total(*d)).max().unwrap_or(0).max(3600) as f32;
    for (d, r) in week.into_iter().zip(t.columns(7, 8.0)) {
        let v = st.screen.total(d) as f32 / max;
        let bar = rect(r.x + 4.0, r.y, r.w - 8.0, r.h - 24.0);
        ui.p.fill(bar, 8.0, c.card);
        let q = rect(bar.x, bar.bottom() - (bar.h * v).max(if v > 0.0 { 8.0 } else { 0.0 }), bar.w, (bar.h * v).max(8.0));
        if v > 0.0 {
            ui.p.fill(q, 8.0, if d == day { c.accent } else { c.accent.alpha(0.38) });
        }
        ui.center(
            weekday_short(d.weekday()).trim_end_matches('.'),
            rect(r.x - 4.0, r.bottom() - 19.0, r.w + 8.0, 16.0),
            11.0,
            if d == day { 600 } else { 400 },
            if d == day { c.text } else { c.faint },
        );
        if d <= today {
            ui.spot(r, &format!("{}: {}", weekday(d.weekday()), span(st.screen.total(d))), 9.0, Act::ScreenDay(d.days() - today.days())).role = Role::Radio(d == day);
        }
    }
    let top = st.screen.top(day, 6);
    if top.is_empty() {
        ui.text(tr("Nothing recorded that day"), a.cut_top(38.0), 13.0, 400, c.faint);
    }
    for (id, s) in top {
        let mut r = a.cut_top(38.0);
        ui.picture(&IconRef::App(id.clone()), r.cut_left(26.0).center(24.0, 24.0));
        r.cut_left(10.0);
        ui.right(&span(s), r.cut_right(74.0), 12.5, 600, c.text);
        ui.text(&st.app_name(&id), r, 13.0, 400, c.text);
    }
}

/// A preview represents the whole app. Never guess between two sessions or use the current player as a fallback.
fn preview_player<'a>(st: &'a State, id: &str) -> Option<&'a Player> {
    if !st.cfg.home.media || st.players.is_empty() {
        return None;
    }
    let windows = st.wins.iter().filter_map(|w| Some((st.owner.get(&w.hwnd)?.as_str(), w.aumid.as_str(), w.exe.as_str())));
    let mut matches = st.players.iter().filter(|p| lumo_core::tasks::media_owner(&p.app, windows.clone()) == Some(id));
    let p = matches.next()?;
    (matches.next().is_none() && (p.can_prev || p.can_play_pause || p.can_next)).then_some(p)
}

/// All windows of one app, as compact Smooth live previews.
fn app_windows(ui: &mut Ui, id: &str) {
    let (st, c) = (ui.st, ui.c);
    let list = st.windows_on(id, ui.ctx.monitor);
    let mut area = ui.p.area();
    let player = preview_player(st, id);
    if let Some(p) = player {
        let keys = area.cut_bottom(TRANSPORT).offset(0.0, -6.0);
        let cmd = |b| Cmd::Preview(p.key, b);
        let toggle = if p.playing { Button::Pause } else { Button::Play };
        super::home::transport_keys(ui, keys, p.playing, p.can_prev.then(|| cmd(Button::Previous)), p.can_play_pause.then(|| cmd(toggle)), p.can_next.then(|| cmd(Button::Next)));
    }
    let rows = list.len().div_ceil(4).max(1);
    let step = ((area.h - 14.0) / rows as f32).min(PREVIEW_STEP_Y);
    for (n, w) in list.iter().enumerate() {
        let r = rect(10.0 + (n % 4) as f32 * PREVIEW_STEP_X, 10.0 + (n / 4) as f32 * step, PREVIEW.0, step - 6.0);
        let on = w.hwnd == st.active;
        if on {
            ui.p.fill(r, 13.0, c.accent.alpha(0.14));
        }
        ui.spot(r, &w.title, 13.0, Act::Window(w.hwnd)).role = Role::Radio(on);
        preview(ui, w, r, true, player);
    }
}
/// The name of a window and what it looks like now. `closes`: with a button for that.
fn preview(ui: &mut Ui, w: &Win, r: Rect, closes: bool, player: Option<&Player>) {
    let mut h = rect(r.x + 8.0, r.y + 3.0, r.w - 11.0, 23.0);
    let x = h.cut_right(22.0);
    if closes {
        ui.icon_button(x.center(20.0, 20.0), g::CLOSE, &format!("{} {}", tr("Close"), w.title), Act::CloseWindow(w.hwnd));
    }
    ui.text(&w.title, h, 11.5, 500, ui.c.text);
    let shot = rect(r.x + 6.0, r.y + 27.0, r.w - 12.0, r.h - 33.0);
    if shot.h <= 0.0 {
        return;
    }
    ui.p.fill(shot, 9.0, ui.c.card);
    if !w.minimized {
        ui.out.thumbs.push(lumo_compose::Thumb::new(w.hwnd, shot));
    } else if let Some(id) = ui.st.owner.get(&w.hwnd) {
        if let (Some(p), Some(t), Some(cover)) = (player, &ui.st.track, &ui.st.cover) {
            if shot.h > 24.0 && p.app.eq_ignore_ascii_case(&t.app) {
                let side = (shot.h - 14.0).min(80.0);
                let tint = music_color(ui.st);
                ui.p.fill_gradient(shot, 9.0, &[(0.0, tint.alpha(0.26)), (1.0, tint.alpha(0.08))], true);
                ui.p.image(&cover.1, shot.center(side, side), 8.0, 1.0);
                return;
            }
        }
        ui.picture(&IconRef::App(id.clone()), shot.center(32.0, 32.0));
    }
}

pub fn body(ui: &mut Ui, w: &What) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    if *w == What::Widget(Island::Memory) {
        let entries = memory_entries(st);
        if entries.is_empty() {
            ui.text(tr("Nothing to show yet"), a.cut_top(MEM_ROW_H).inset(4.0, 0.0), 13.0, 500, c.faint);
        } else {
            for (idx, (name, exe, icon_key, mem, can_close)) in entries.into_iter().enumerate() {
                let card = a.cut_top(MEM_ROW_H).inset(0.0, 3.0);
                ui.card(card);
                let mut r = card.inset(12.0, 0.0);
                ui.picture(&IconRef::App(icon_key), r.cut_left(30.0).center(28.0, 28.0));
                r.cut_left(11.0);
                if can_close {
                    let close_lbl = tr("Close");
                    let cw = (ui.p.measure(close_lbl, 11.5, 700) + 20.0).max(50.0);
                    let cb = r.cut_right(cw).center(cw, 26.0);
                    ui.p.fill(cb, 13.0, c.track);
                    ui.center(close_lbl, cb, 11.5, 700, c.text);
                    ui.spot(cb, &format!("{close_lbl} {name}"), 13.0, Act::CloseExe(exe));
                    r.cut_right(8.0);
                }
                let mb = mem / (1024 * 1024);
                let mem_txt = if mb >= 1024 { bytes(mem) } else { format!("{} {}", mb.max(1), tr("MB")) };
                let mw = ui.p.measure(&mem_txt, 13.0, 700) + 4.0;
                ui.right(&mem_txt, r.cut_right(mw), 13.0, 700, c.text);
                r.cut_right(7.0);
                let dot = r.cut_right(10.0);
                let dot_col = MEM_COLORS.get(idx).copied().unwrap_or(c.faint);
                ui.p.circle(dot.cx(), dot.cy(), 3.8, dot_col);
                r.cut_right(6.0);
                ui.text(&name, r, 13.8, 700, c.text);
            }
        }

        // "Start with Windows" interactive toggles section.
        a.cut_top(14.0);
        ui.text(tr("Start with Windows"), a.cut_top(26.0).inset(4.0, 0.0), 13.0, 700, c.dim);
        let s_count = st.startup_apps.len().max(1);
        let s_card = a.cut_top(s_count as f32 * STARTUP_ROW_H);
        ui.card(s_card);
        if st.startup_apps.is_empty() {
            ui.center(tr("No startup apps detected"), s_card, 13.0, 500, c.faint);
        } else {
            let mut list = s_card;
            for (idx, item) in st.startup_apps.iter().enumerate() {
                let row = list.cut_top(STARTUP_ROW_H);
                if item.writable {
                    ui.toggle(row, 14.0, c.card_radius, item.enabled, &item.name, Act::ToggleStartup(item.id.clone()));
                } else {
                    let (track, thumb) = c.toggle_colors(item.enabled);
                    let t = rect(row.right() - 14.0 - 46.0, row.cy() - 13.0, 46.0, 26.0);
                    ui.p.fill(t, 13.0, track.alpha(0.60));
                    let x = if item.enabled { t.right() - 13.0 } else { t.x + 13.0 };
                    ui.p.circle(x, t.cy(), 9.0, thumb.alpha(0.72));
                }
                let mut inner = row.inset(14.0, 0.0);
                let icon_box = inner.cut_left(30.0).center(28.0, 28.0);
                let resolved = (!item.icon_key.is_empty()).then(|| st.icon(&item.icon_key)).flatten();
                if let Some(bmp) = resolved {
                    ui.p.image_fit(&bmp, icon_box, 1.0);
                } else {
                    ui.p.fill(icon_box, 8.0, c.track);
                    ui.p.icon(g::POWER, icon_box, 17.0, c.dim);
                }
                inner.cut_left(11.0);
                inner.cut_right(60.0);
                let sub = if item.enabled { tr("Every time you sign in") } else { tr("Only when you open it") };
                ui.text(&item.name, rect(inner.x, inner.y + 10.0, inner.w, 20.0), 14.0, 700, c.text);
                ui.text(sub, rect(inner.x, inner.y + 31.0, inner.w, 18.0), 12.2, 500, c.dim);
                if idx + 1 < st.startup_apps.len() {
                    ui.p.fill(rect(row.x + 14.0, row.bottom() - 0.5, row.w - 28.0, 1.0), 0.0, c.line);
                }
            }
        }

        // Bottom grouped action card: "All startup apps >" and "Task Manager >".
        a.cut_top(14.0);
        let foot = a.cut_top(106.0);
        ui.card(foot);
        let r1 = rect(foot.x, foot.y, foot.w, 52.5);
        let r2 = rect(foot.x, foot.y + 53.5, foot.w, 52.5);
        ui.p.fill(rect(foot.x + 14.0, foot.y + 53.0, foot.w - 28.0, 1.0), 0.0, c.line);
        for (row, gl, label, act) in [
            (r1, g::SETTINGS, tr("All startup apps"), Act::OpenStartupSettings),
            (r2, g::ACTIVITY, tr("Task Manager"), Act::OpenTaskManager),
        ] {
            ui.spot(row, label, c.card_radius, act);
            let mut inner = row.inset(16.0, 0.0);
            ui.p.icon(gl, inner.cut_left(24.0), 20.0, c.text);
            inner.cut_left(12.0);
            ui.p.icon(g::RIGHT, inner.cut_right(16.0), 15.0, c.dim);
            ui.text(label, inner, 14.5, 700, c.text);
        }
        return;
    }
    if *w == What::Widget(Island::Ai) {
        let now = utc(st);
        let owned: Vec<(Option<Plan>, Option<lumo_platform::agents::AgentActivity>)> = ai_entries(st)
            .into_iter()
            .map(|e| match e {
                AiEntry::Plan(p, a) => (Some(p.clone()), a.cloned()),
                AiEntry::StatusOnly(a) => (None, Some(a.clone())),
            })
            .collect();
        for (p, act) in &owned {
            let h = match (p, act) {
                (Some(p), _) => plan_height(p, now),
                (None, Some(a)) => 26.0 + HEAD + if a.working { 36.0 } else { 20.0 } + 10.0,
                _ => continue,
            };
            let r = a.cut_top(h);
            let card_r = rect(r.x, r.y, r.w, r.h - 10.0);
            match (p, act) {
                (Some(p), act) => plan_card(ui, card_r, p, act.as_ref()),
                (None, Some(act)) => agent_status_card(ui, card_r, act),
                _ => {}
            }
        }
        return;
    }
    if *w != What::Widget(Island::Wallpaper) {
        return;
    }
    for row in st.wallpapers.chunks(3) {
        for (p, r) in row.iter().zip(a.cut_top(88.0).columns(3, 8.0)) {
            let r = rect(r.x, r.y, r.w, r.h - 8.0);
            match st.icon(&format!("wall:{p}")) {
                Some(b) => ui.p.image(&b, r, 12.0, 1.0),
                None => ui.p.fill(r, 12.0, ui.c.card),
            }
            let name = lumo_platform::util::file_stem(p);
            ui.spot(r, &name, 12.0, Act::Wallpaper(p.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> State {
        let mut st = State::new(Default::default(), lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        st.owner.insert(1, "Player".into());
        st.wins.push(Win { hwnd: 1, title: "Other.exe".into(), aumid: "Player.Id".into(), exe: r"C:\Apps\Player.exe".into(), pid: 1, minimized: false, monitor: 1 });
        for (key, app) in [(1, "Other.exe"), (2, "player.EXE")] {
            st.players.push(Player { key, app: app.into(), playing: key == 1, can_play_pause: true, can_prev: false, can_next: false });
        }
        st
    }

    #[test]
    fn shared_executable_does_not_target_another_profile() {
        let mut st = example();
        st.owner.insert(2, "Work".into());
        st.wins.push(Win { hwnd: 2, aumid: "Work.Id".into(), ..st.wins[0].clone() });
        assert!(preview_player(&st, "Player").is_none());
        assert!(preview_player(&st, "Work").is_none());
        st.players[1].app = "Work.Id".into();
        assert!(preview_player(&st, "Player").is_none());
        assert_eq!(preview_player(&st, "Work").unwrap().key, 2);
    }

    #[test]
    fn preview_targets_the_owner_even_when_paused() {
        let mut st = example();
        assert_eq!(preview_player(&st, "Player").unwrap().key, 2);
        assert!(preview_player(&st, "Unrelated").is_none());
        for name in ["PLAYER.ID", "player", r"C:\Apps\Player.exe"] {
            st.players[1].app = name.into();
            assert_eq!(preview_player(&st, "Player").unwrap().key, 2);
        }
        st.players.pop();
        assert!(preview_player(&st, "Player").is_none());
    }

    #[test]
    fn preview_has_no_controls_for_ambiguous_disabled_or_read_only_sessions() {
        let mut st = example();
        st.players[0].app = "Player.exe".into();
        assert!(preview_player(&st, "Player").is_none());
        st.players.pop();
        st.cfg.home.media = false;
        assert!(preview_player(&st, "Player").is_none());
        st.cfg.home.media = true;
        st.players[0].can_play_pause = false;
        assert!(preview_player(&st, "Player").is_none());
        st.players[0].can_next = true;
        assert!(preview_player(&st, "Player").is_some());
    }

    #[test]
    fn preview_reserves_one_row_per_app_and_respects_screen_height() {
        let mut st = example();
        let mut ctx = Ctx { w: 1366.0, h: 768.0, monitor: 1, apps: 1 };
        let what = What::Windows("Player".into());
        let height = size(&st, ctx, &what).1;
        st.cfg.home.media = false;
        assert_eq!(height, size(&st, ctx, &what).1 + TRANSPORT);
        st.cfg.home.media = true;
        ctx.h = 240.0;
        assert_eq!(size(&st, ctx, &what).1, 150.0);
    }
}
