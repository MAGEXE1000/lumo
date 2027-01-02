//! The bar: 4->5 Smooth floating pills (Apps, Center Date/Pill, Live Activity, Clock+Badge, Status+Tray)
//! plus the unified standalone/in-pill notification & screenshot toast card.
use crate::state::*;
use crate::ui::*;
use lumo_compose::painter::Shared;
use lumo_compose::{Align, TextStyle};
use lumo_core::agents::Phase;
use lumo_core::color::{rgb, Color, Palette};
use lumo_core::config::{Ai, Count, Detail, DiskShows, Indicator, Island, PillIdle};
use lumo_core::date::{countdown, minutes, Date};
use lumo_core::feeds::Sky;
use lumo_core::i18n::{capital, long_date, plural, span, tr, weekday_short};
use lumo_core::{rect, Rect};

/// The sprite of the mark, among those of the apps.
const START: &str = "start:";
const SHOT_GAP: f32 = 6.0;
pub const SHOT_ROUND: f32 = 8.0;
pub const CODE_SIZE: (f32, f32) = (366.0, 134.0);
const REC_RED: Color = rgb(0xe5534b);

/// Resting bar height in DIPs (Smooth default 44).
pub fn height(st: &State) -> f32 {
    st.cfg.bar.height
}

/// Effective app icon size inside the bar (generous 26 DIP default, never overflows bar height).
pub fn app_icon_size(st: &State) -> f32 {
    st.cfg.bar.icon_size.min((st.cfg.bar.height - 14.0).max(16.0))
}

/// Horizontal slot width for each app button in the Apps island.
pub fn slot(st: &State) -> f32 {
    (app_icon_size(st) + 12.0).clamp(30.0, 44.0)
}

/// Horizontal width of each left utility button (Start, Search, Task View, Clipboard).
pub fn util_slot(st: &State) -> f32 {
    (st.cfg.bar.height - 10.0).clamp(26.0, 36.0)
}

/// Fixed horizontal space inside the Apps island: padding + utility buttons + divider.
pub fn apps_fixed(st: &State) -> f32 {
    let n = 1 + st.cfg.bar.show_search as usize + st.cfg.bar.show_switcher as usize + st.cfg.bar.show_clips as usize;
    12.0 + n as f32 * util_slot(st) + 12.0
}

fn shot_h(st: &State) -> f32 {
    (height(st) - 12.0).clamp(22.0, 32.0)
}

/// Lays things out from left to right. Without a painter it only measures.
struct Flow<'u, 'a, 'p> {
    ui: Option<&'u mut Ui<'a, 'p>>,
    sh: &'u Shared,
    c: Palette,
    x: f32,
    h: f32,
}
impl<'a, 'p> Flow<'_, 'a, 'p> {
    fn add(&mut self, w: f32, f: impl FnOnce(&mut Ui<'a, 'p>, Rect)) {
        let r = rect(self.x, 0.0, w, self.h);
        if let Some(ui) = &mut self.ui {
            f(ui, r);
        }
        self.x += w;
    }
    fn gap(&mut self, w: f32) {
        self.x += w;
    }
    fn text(&mut self, s: &str, size: f32, weight: u16, col: Color) {
        self.sized(s, s, size, weight, col);
    }
    /// Text in the space `like` would take, so that the island does not twitch with every digit.
    fn sized(&mut self, s: &str, like: &str, size: f32, weight: u16, col: Color) {
        let w = self.sh.measure(s, size, weight, None).0.max(self.sh.measure(like, size, weight, None).0).ceil() + 1.0;
        self.add(w, |ui, r| ui.text(s, r, size, weight, col));
    }
    fn icon(&mut self, glyph: char, size: f32, col: Color) {
        self.add(size + 2.0, |ui, r| ui.p.icon(glyph, r, size, col));
    }
}

pub fn size(st: &State, sh: &Shared, ctx: Ctx, i: Island) -> (f32, f32) {
    let h = if i == Island::Pill { pill_height(st) } else { height(st) };
    let mut f = Flow { ui: None, sh, c: st.pal, x: 0.0, h };
    island(&mut f, st, ctx, i);
    (f.x.ceil(), h)
}

fn toast_has_actions(_t: &Toast) -> bool {
    false
}

/// Dimensions of the notification / screenshot toast card (both standalone `What::Toast` and `Pill::Toast`).
pub fn toast_size(_st: &State) -> (f32, f32) {
    (376.0, 88.0)
}

pub fn pill_height(st: &State) -> f32 {
    match st.pill() {
        Pill::Toast => toast_size(st).1,
        Pill::Code => match &st.code {
            Some(c) if !c.compact => CODE_SIZE.1,
            _ => height(st),
        },
        _ => height(st),
    }
}

pub fn draw(ui: &mut Ui, i: Island) {
    let (st, ctx, c, h) = (ui.st, ui.ctx, ui.c, ui.p.area().h);
    let sh = ui.p.shared();
    if let Some(whole) = whole(st, i) {
        let a = ui.p.area();
        let rad = super::radius(st, &What::Island(i), a.h);
        let s = ui.spot(a, &whole.0, rad, whole.1);
        s.alt = Act::Open(What::Menu(Menu::Bar));
        s.detail = detail(st, i);
        // Expanded Toast, Code, Undo & idle Update pills carry their own action buttons; suppress outer capsule hover overlay.
        if i == Island::Pill
            && (matches!(st.pill(), Pill::Toast | Pill::Code | Pill::Undo)
                || (st.pill() == Pill::Update && !st.update.busy()))
        {
            s.glow = None;
        }
        s.take = st.shot.map(|s| s.id).filter(|_| i == Island::Pill && st.pill() == Pill::Shot);
        s.tip = match i {
            Island::Ai if st.cfg.ai.detail == Detail::Rings => Some(s.detail.clone()),
            Island::ShowDesktop => Some(s.label.clone()),
            _ => None,
        };
    }
    island(&mut Flow { ui: Some(ui), sh, c, x: 0.0, h }, st, ctx, i);
}

/// What an island says, in words.
fn detail(st: &State, i: Island) -> String {
    let s = &st.stats;
    match i {
        Island::Clock => {
            let day = Date::of(st.now);
            format!("{}, {}", long_date(day), st.clock(minutes(st.now)))
        }
        Island::Memory if s.mem_total > 0 => format!("{}, {}", percent(s.mem_used as f32 / s.mem_total as f32), bytes(s.mem_used)),
        Island::Cpu => percent(s.cpu),
        Island::Disk => s.disks.first().map_or(String::new(), |d| match st.cfg.bar.disk {
            DiskShows::Free => format!("{}: {}", d.letter, tr("{} free").replace("{}", &bytes(d.free))),
            DiskShows::Activity => format!("{}: {}", d.letter, tr("{} active").replace("{}", &percent(d.busy))),
        }),
        Island::Network => format!("{} {}, {} {}", tr("Download"), speed(s.down), tr("Upload"), speed(s.up)),
        Island::Ai => {
            let mut parts: Vec<String> = on_bar(st).map(|(p, w)| format!("{} {}", p.name, percent(st.cfg.ai.shown(w.used / 100.0)))).collect();
            let working: Vec<&str> = st.ai_status.agents.iter().filter(|a| a.working).map(|a| a.name.as_str()).collect();
            if !working.is_empty() {
                parts.push(format!("{}: {}", tr("Working"), working.join(", ")));
            }
            let what = if st.cfg.ai.count == Count::Left && !parts.is_empty() { format!("{} ", tr("Left:")) } else { String::new() };
            what + &parts.join(", ")
        }
        Island::ScreenTime => span(st.screen.total(Date::of(st.now))),
        _ => String::new(),
    }
}

/// Islands that are one big button: what they are called and what they open.
fn whole(st: &State, i: Island) -> Option<(String, Act)> {
    let w = |s: &'static str| Some((tr(s).to_string(), Act::Toggle(What::Widget(i))));
    match i {
        Island::Pill => Some(match st.pill() {
            Pill::AppVolume => {
                let app = st
                    .active_app_vol_osd()
                    .filter(|o| o.matched_app)
                    .map(|o| st.app_name(&o.app))
                    .unwrap_or_else(|| tr("Volume").to_string());
                (app, Act::Toggle(What::Quick(Quick::Main)))
            }
            Pill::Toast => {
                let t = st.toast.as_ref()?;
                (
                    format!("{}: {}. {}", t.note.app, t.note.title, t.note.body),
                    if t.shot_id.is_some() {
                        Act::Open(What::Shot)
                    } else {
                        match &t.to {
                            To::Sender => Act::NoteOpen(t.note.id),
                            To::Thread(id) => Act::Agent(id.clone()),
                            To::Update => Act::Open(What::Update),
                        }
                    },
                )
            }
            Pill::Agents => match st.busy_agents()[..] {
                [a] => (format!("{}: {}", a.title, doing(a.phase)), Act::Agent(a.id.clone())),
                _ => ("T3 Code".into(), st.t3().map_or(Act::Toggle(What::Home), |a| Act::App(a.id.clone()))),
            },
            Pill::Undo => (tr("Undo").into(), Act::UndoDelete),
            Pill::Transfer => {
                let t = st.active_transfer()?;
                (t.name.clone(), Act::TransferOpen(t.id.clone()))
            }
            Pill::Shelf => (tr("File Shelf").into(), Act::OpenShelf),
            Pill::Shot => (tr("Screenshot").into(), Act::Open(What::Shot)),
            Pill::Code => (format!("{}: {}", tr("Copy"), st.code.as_ref()?.digits), Act::CopyCode),
            Pill::Update => {
                if st.update.busy() {
                    (tr("Fetching the new version").into(), Act::Open(What::Update))
                } else {
                    let ver = st.update.newer().map(|r| r.version.to_string()).unwrap_or_default();
                    (tr("Update {}").replace("{}", &ver), Act::Open(What::Update))
                }
            }
            Pill::Call => {
                let call = st.active_call()?;
                (format!("{} · {}", call.info.app, call.info.detail), Act::Toggle(What::Call))
            }
            Pill::Media => (st.track.as_ref().map(|t| format!("{} – {}", t.title, t.artist))?, Act::Toggle(What::Music)),
            _ => (tr("Home").to_string(), Act::Toggle(What::Home)),
        }),
        Island::Clock => Some((tr("Notifications").into(), Act::Toggle(What::Notifications))),
        Island::Memory => w("Memory"),
        Island::Cpu => w("Processor"),
        Island::Disk => w("Disks"),
        Island::Network => w("Network"),
        Island::Ai => Some((tr("AI Hub").into(), Act::OpenAi)),
        Island::Github => w("GitHub"),
        Island::ScreenTime => w("Screen time"),
        Island::Wallpaper => w("Wallpaper"),
        Island::ShowDesktop => Some((super::settings::island_name(i).into(), Act::ShowDesktop)),
        Island::Activity | Island::Status | Island::Apps | Island::Tray => None,
    }
}

/// The AI accounts on the bar, each with the limit that stands for it.
fn on_bar(st: &State) -> impl Iterator<Item = (&lumo_core::usage::Plan, lumo_core::usage::Window)> {
    let seats = lumo_core::usage::seats(&st.cfg.ai, &st.accounts);
    st.accounts.iter().zip(seats).filter(|x| x.1 == lumo_core::config::Seat::Bar).filter_map(|(p, _)| Some((p, p.main(st.cfg.ai.number, utc(st))?)))
}

pub fn percent(v: f32) -> String {
    lumo_core::i18n::percent((v.clamp(0.0, 1.0) * 100.0).round() as u32)
}
pub fn load_color(c: &Palette, v: f32) -> Color {
    if v > 0.92 {
        c.bad
    } else if v > 0.8 {
        c.warn
    } else {
        c.accent
    }
}
/// The empty part next to it. That is all there is to see of a limit with nothing left, so it has to say so.
pub fn load_track(c: &Palette, v: f32) -> Color {
    if v > 0.8 {
        load_color(c, v).alpha(0.3)
    } else {
        c.track
    }
}
/// How far a limit is used, in words.
pub fn limit(ai: &Ai, used: f32) -> String {
    let p = percent(ai.shown(used / 100.0));
    match ai.count {
        Count::Left => tr("{} left").replace("{}", &p),
        Count::Used => p,
    }
}
pub fn speed(v: f64) -> String {
    format!("{}{}", bytes(v as u64), tr("/s"))
}

fn gauge(f: &mut Flow, v: f32, glyph: char) {
    let c = f.c;
    f.add(24.0, |ui, r| {
        ui.p.ring(r.cx(), r.cy(), 11.0, 2.4, v, load_color(&c, v), c.track);
        ui.p.icon(glyph, r, 10.0, c.dim);
    });
}

pub fn sky_glyph(s: Sky, day: bool) -> char {
    match s {
        Sky::Clear if day => g::SUN,
        Sky::Clear => g::MOON,
        Sky::Partly if day => g::SKY_PARTLY,
        Sky::Partly | Sky::Cloudy => g::SKY_CLOUDY,
        Sky::Fog => g::SKY_FOG,
        Sky::Rain => g::SKY_RAIN,
        Sky::Snow => g::SKY_SNOW,
        Sky::Storm => g::SKY_STORM,
    }
}
pub fn degrees(st: &State, t: f32) -> String {
    let t = if st.cfg.weather.units == lumo_core::config::Units::Fahrenheit { t * 1.8 + 32.0 } else { t };
    format!("{}°", t.round() as i32)
}
pub fn net_glyph(st: &State) -> char {
    let n = &st.net;
    if n.name.is_empty() {
        g::OFFLINE
    } else if n.wireless {
        g::WIFI[n.bars.min(4) as usize]
    } else {
        g::ETHERNET
    }
}
pub fn volume_glyph(st: &State) -> char {
    let s = &st.sound;
    match (s.volume * 100.0) as u32 {
        _ if s.muted => g::MUTE,
        0 => g::VOLUME[0],
        1..=33 => g::VOLUME[1],
        34..=66 => g::VOLUME[2],
        _ => g::VOLUME[3],
    }
}
pub fn battery_glyph(b: &lumo_platform::power::Battery) -> char {
    let i = (b.percent as usize + 5) / 10;
    if b.plugged {
        g::CHARGING[i.min(10)]
    } else {
        g::BATTERY[i.min(10)]
    }
}

fn pinned_tray(st: &State) -> impl Iterator<Item = usize> + '_ {
    st.cfg.bar.tray_pins.iter().filter_map(|key| st.tray.iter().position(|t| t.available() && t.pin_key == *key))
}

fn tray(f: &mut Flow, st: &State, ctx: Ctx) {
    let pins: Vec<_> = pinned_tray(st).collect();
    if pins.is_empty() {
        return;
    }
    let btn = (f.h - 4.0).clamp(24.0, 32.0);
    let slots = ((ctx.w * 0.18 / btn) as usize).max(2);
    let visible = if pins.len() > slots { slots - 1 } else { pins.len() };
    f.gap(5.0);
    for &i in &pins[..visible] {
        f.add(btn, |ui, r| super::quick::tray_icon(ui, i, r.center(btn, btn)));
    }
    if visible < pins.len() {
        f.add(34.0, |ui, r| {
            let q = r.center(34.0, btn);
            ui.center(&format!("+{}", pins.len() - visible), q, 12.0, 600, ui.c.dim);
            ui.spot(q, tr("In the background"), (btn * 0.35).min(11.0), Act::Open(What::Background));
        });
    }
    f.gap(5.0);
}

fn clock_island(f: &mut Flow, st: &State) {
    let c = f.c;
    let day = Date::of(st.now);
    f.gap(14.0);
    f.sized(&st.clock(minutes(st.now)), &st.clock(23 * 60 + 59), 14.0, 700, c.text);
    f.gap(7.0);
    f.text(&format!("{} {}", weekday_short(day.weekday()), day.d), 12.5, 600, c.dim);
    let unread = st.visible_notif_count();
    if unread > 0 {
        f.gap(8.0);
        let badge = if unread > 99 { "99+".to_string() } else { unread.to_string() };
        let bh = (f.h - 18.0).clamp(20.0, 24.0);
        let bw = (f.sh.measure(&badge, 11.0, 700, None).0.ceil() + 12.0).max(bh);
        let badge_col = c.accent;
        f.add(bw, |ui, r| {
            let b = r.center(bw, bh);
            ui.out.sprites.push(Sprite {
                key: "clock:unread".into(),
                r: b,
                draw: Drawn::BadgePill { text: badge.clone(), bg: badge_col, fg: ink_on(badge_col) },
                magnify: false,
                delay_ms: 0,
            });
        });
        f.gap(8.0);
    } else {
        f.gap(14.0);
    }
}

fn activity_island(f: &mut Flow, st: &State) {
    let c = f.c;
    let Some(kind) = st.activity_pill() else { return };
    let btn = (f.h - 10.0).clamp(26.0, 34.0);
    let icon_s = (f.h - 14.0).clamp(20.0, 28.0);
    match kind {
        ActivityPill::Call => {
            let Some(call) = st.active_call() else { return };
            let compact = st.compact_activity.get();
            let mic_muted = st.sound.mic_muted;
            let call_muted = st.sound.call_muted;
            let elapsed = countdown(call.elapsed_secs(std::time::Instant::now()));
            let body_start = f.x;
            f.gap(if compact { 7.0 } else { 8.0 });
            f.add(icon_s, |ui, r| {
                let ir = r.center(icon_s, icon_s);
                let bmp = (!call.activity.icon_key.starts_with("demo:"))
                    .then(|| st.icon(&call.activity.icon_key).or_else(|| st.icon(&call.info.key)))
                    .flatten();
                if let Some(b) = bmp {
                    ui.p.image_fit(&b, ir, 1.0);
                } else {
                    let glyph = match call.info.kind {
                        lumo_core::live::CallKind::Party => g::GAME,
                        lumo_core::live::CallKind::VideoCall => g::CAMERA,
                        _ => g::PHONE,
                    };
                    ui.p.circle(ir.cx(), ir.cy(), icon_s / 2.0, call.info.color);
                    ui.p.icon(glyph, ir, icon_s * 0.54, ink_on(call.info.color));
                }
            });
            if compact {
                f.gap(7.0);
            } else {
                f.gap(8.0);
                f.sized(&elapsed, "8:88", 13.0, 700, if mic_muted { c.bad } else { c.good });
                f.gap(9.0);
            }
            let body_end = f.x;
            if let Some(ui) = &mut f.ui {
                let acts = st.live_activities();
                let body_r = rect(body_start + 3.0, 3.0, (body_end - body_start - 4.0).max(20.0), f.h - 6.0);
                let s = ui.spot(body_r, &call.info.app, (f.h - 6.0) / 2.0, Act::Toggle(What::Call));
                s.glow = None;
                s.alt = Act::Open(What::Menu(Menu::Bar));
                s.tip = Some(if acts.len() >= 2 {
                    let idx = st.active_activity_index().min(acts.len() - 1) + 1;
                    format!("{} · {idx}/{} · Scroll to switch", call.info.app, acts.len())
                } else {
                    call.info.app.clone()
                });
            }
            // Direct inline 1-click Mic mute button (always kept in both full & compact Call pill!).
            f.add(btn, |ui, r| {
                let b = r.center(btn, btn);
                let (bg, fg) = if mic_muted { (REC_RED, Color::WHITE) } else { (c.track, c.text) };
                ui.p.circle(b.cx(), b.cy(), btn / 2.0, bg);
                ui.p.icon(if mic_muted { g::MIC_OFF } else { g::MIC }, b, 16.0, fg);
                let lbl = if mic_muted { tr("Unmute") } else { tr("Mute") };
                let s = ui.spot(b, lbl, btn / 2.0, Act::ToggleMicMute);
                s.role = Role::Toggle(mic_muted);
                s.tip = Some(lbl.into());
            });
            f.gap(if compact { 5.0 } else { 6.0 });
            // Direct inline 1-click Headset/Sound deafen button (always kept in both full & compact Call pill!).
            f.add(btn, |ui, r| {
                let b = r.center(btn, btn);
                let (bg, fg) = if call_muted { (REC_RED, Color::WHITE) } else { (c.track, c.text) };
                ui.p.circle(b.cx(), b.cy(), btn / 2.0, bg);
                ui.p.icon(if call_muted { g::MUTE } else { g::HEADPHONES }, b, 16.0, fg);
                let s = ui.spot(b, tr("Sound"), btn / 2.0, Act::ToggleCallMute);
                s.role = Role::Toggle(call_muted);
                s.tip = Some(tr("Sound").into());
            });
            f.gap(if compact { 5.0 } else { 6.0 });
            // Direct inline 1-click Coda Voice Mixer button (emerald/accent glow when live).
            let voice_on = st.cfg.voice.enabled;
            f.add(btn, |ui, r| {
                let b = r.center(btn, btn);
                let (bg, fg) = if voice_on { (c.good, ink_on(c.good)) } else { (c.track, c.text) };
                ui.p.circle(b.cx(), b.cy(), btn / 2.0, bg);
                ui.p.icon(g::VOICE_MIXER, b, 15.5, fg);
                let s = ui.spot(b, tr("Voice Mixer"), btn / 2.0, Act::OpenVoice);
                s.role = Role::Toggle(voice_on);
                s.tip = Some(tr("Voice Mixer").into());
            });
            f.gap(6.0);
        }
        ActivityPill::Recording => {
            let Some(rec) = st.active_recording() else { return };
            let now = std::time::Instant::now();
            let native = st.native_recording.as_ref();
            let paused = native.is_some_and(|n| n.paused);
            let elapsed_s = native
                .map(|n| n.elapsed(now).as_secs() as i64)
                .unwrap_or_else(|| rec.elapsed_secs(now));
            let elapsed = countdown(elapsed_s);
            let body_start = f.x;
            f.gap(8.0);
            f.add(icon_s, |ui, r| {
                let ir = r.center(icon_s, icon_s);
                let bmp = (!rec.activity.icon_key.starts_with("demo:") && native.is_none())
                    .then(|| st.icon(&rec.activity.icon_key).or_else(|| st.icon(&rec.info.key)))
                    .flatten();
                if let Some(b) = bmp {
                    ui.p.image_fit(&b, ir, 1.0);
                } else {
                    let tint = if paused { c.warn } else { REC_RED };
                    ui.p.circle(ir.cx(), ir.cy(), icon_s / 2.0, tint.alpha(0.22));
                    ui.p.icon(if paused { g::PAUSE } else { g::RECORD }, ir, icon_s * 0.54, tint);
                }
                if !paused {
                    let dot = rect(ir.right() - 8.0, ir.bottom() - 8.0, 9.0, 9.0);
                    ui.out.sprites.push(Sprite {
                        key: "act:rec:dot".into(),
                        r: dot,
                        draw: Drawn::PulseDot { col: REC_RED },
                        magnify: false,
                        delay_ms: 0,
                    });
                }
            });
            f.gap(8.0);
            f.sized(&elapsed, "8:88", 13.0, 700, if paused { c.warn } else { REC_RED });
            f.gap(9.0);
            let body_end = f.x;
            if let Some(ui) = &mut f.ui {
                let body_r = rect(body_start + 3.0, 3.0, (body_end - body_start - 4.0).max(20.0), f.h - 6.0);
                let s = ui.spot(body_r, &rec.info.app, (f.h - 6.0) / 2.0, Act::Toggle(What::Call));
                s.glow = None;
                s.alt = Act::Open(What::Menu(Menu::Bar));
                s.tip = Some(rec.info.app.clone());
            }
            if native.is_some() {
                f.add(btn, |ui, r| {
                    let b = r.center(btn, btn);
                    let (bg, fg) = if paused { (c.accent, c.on_accent) } else { (c.track, c.text) };
                    ui.p.circle(b.cx(), b.cy(), btn / 2.0, bg);
                    ui.p.icon(if paused { g::PLAY } else { g::PAUSE }, b, 13.5, fg);
                    let lbl = if paused { tr("Resume") } else { tr("Pause") };
                    let s = ui.spot(b, lbl, btn / 2.0, Act::ToggleRecordPause);
                    s.role = Role::Toggle(paused);
                    s.tip = Some(lbl.into());
                });
                f.gap(6.0);
            }
            // Direct inline 1-click Stop Recording button (NEVER mic/headset!).
            f.add(btn, |ui, r| {
                let b = r.center(btn, btn);
                ui.p.circle(b.cx(), b.cy(), btn / 2.0, REC_RED);
                ui.p.icon(g::STOP, b, 13.5, Color::WHITE);
                let s = ui.spot(b, tr("Stop recording"), btn / 2.0, Act::StopRecording);
                s.tip = Some(tr("Stop recording").into());
            });
            f.gap(6.0);
        }
        ActivityPill::Media => {
            // Music/Video pill: NEVER shows a mic mute button — shows album art, capped title
            // (<= 136 DIP, total <= 216 DIP so Island::Apps is NEVER evicted!), and upgraded Wave.
            // When `compact_activity` is active (Start/panel open or tight screen), collapses to a
            // sleek ~76 DIP art + live wave capsule!
            let Some(t) = &st.track else { return };
            let compact = st.compact_activity.get();
            let art = (f.h - 12.0).clamp(24.0, 28.0);
            let body_start = f.x;
            f.gap(7.0);
            f.add(art, |ui, r| {
                let r = r.center(art, art);
                match &st.cover {
                    Some(k) => ui.p.image(&k.1, r, 7.0, 1.0),
                    None if t.is_video() => {
                        ui.p.fill(r, 7.0, c.card);
                        ui.p.icon(g::VIDEO, r, (art * 0.56).clamp(13.0, 17.0), c.accent);
                    }
                    None => ui.picture(&IconRef::App(t.app.clone()), r),
                }
            });
            if compact {
                f.gap(8.0);
                f.add(24.0, |ui, r| ui.out.wave = Some((r.center(24.0, 16.0), music_color(st))));
                f.gap(9.0);
            } else {
                f.gap(8.0);
                let tw = f.sh.measure(&t.title, 13.0, 700, None).0.ceil();
                let aw = if t.artist.is_empty() { 0.0 } else { f.sh.measure(&t.artist, 11.8, 500, None).0.ceil() + 6.0 };
                let shown = (tw + aw + 2.0).clamp(58.0, 136.0);
                f.add(shown, |ui, r| {
                    let style = Ui::style(13.0, 700, c.text, Align::Left);
                    if tw > r.w && st.cfg.look.marquee && st.cfg.look.animations {
                        ui.out.marquee = Some((r, t.title.clone(), style));
                    } else if tw > r.w {
                        // Trim gracefully with ellipsis so long YouTube titles never emit `does not fit`.
                        let ell = "…";
                        let ell_w = ui.p.measure(ell, 13.0, 700);
                        let budget = (r.w - ell_w - 1.5).max(0.0);
                        let mut cut = 0usize;
                        for (idx, ch) in t.title.char_indices() {
                            let end = idx + ch.len_utf8();
                            if ui.p.measure(&t.title[..end], 13.0, 700) <= budget {
                                cut = end;
                            } else {
                                break;
                            }
                        }
                        let clipped = if cut > 0 { format!("{}…", t.title[..cut].trim_end()) } else { ell.to_string() };
                        ui.p.text(&clipped, r, style);
                    } else {
                        ui.p.text(&t.title, rect(r.x, r.y, tw, r.h), style);
                        let rem = r.w - tw - 6.0;
                        if !t.artist.is_empty() && rem >= 32.0 {
                            let a_w = ui.p.measure(&t.artist, 11.8, 500);
                            if a_w <= rem {
                                ui.text(&t.artist, rect(r.x + tw + 6.0, r.y, rem, r.h), 11.8, 500, c.dim);
                            }
                        }
                    }
                });
                f.gap(9.0);
                f.add(24.0, |ui, r| ui.out.wave = Some((r.center(24.0, 16.0), music_color(st))));
                f.gap(11.0);
            }
            let body_end = f.x;
            if let Some(ui) = &mut f.ui {
                let a = rect(body_start, 0.0, body_end - body_start, f.h);
                let s = ui.spot(a, &format!("{} – {}", t.title, t.artist), f.h / 2.0, Act::Toggle(What::Music));
                s.alt = Act::Open(What::Menu(Menu::Bar));
                s.tip = Some(if t.artist.is_empty() { t.title.clone() } else { format!("{} · {}", t.title, t.artist) });
            }
        }
    }
    // Crisp pagination dots (`• ◦`) along bottom center whenever >= 2 live activities can be cycled.
    let acts = st.live_activities();
    if acts.len() >= 2 && f.x >= 44.0 {
        let active_idx = st.active_activity_index().min(acts.len() - 1);
        let n = acts.len().min(4);
        let shown_active = active_idx % n;
        let total_w = (n as f32 - 1.0) * 6.5 + 4.0;
        let cx0 = (f.x - total_w) * 0.5;
        let dy = f.h - 3.6;
        if let Some(ui) = &mut f.ui {
            for idx in 0..n {
                let on = idx == shown_active;
                let col = if on { c.text.alpha(0.95) } else { c.text.alpha(0.38) };
                ui.p.circle(cx0 + idx as f32 * 6.5 + 2.0, dy, if on { 2.0 } else { 1.5 }, col);
            }
        }
    }
}

fn island(f: &mut Flow, st: &State, ctx: Ctx, i: Island) {
    let c = f.c;
    let day = Date::of(st.now);
    match i {
        Island::Pill => return pill(f, st),
        Island::Activity => return activity_island(f, st),
        Island::Clock => return clock_island(f, st),
        Island::Apps => return apps(f, st, ctx),
        Island::Tray => return tray(f, st, ctx),
        Island::ShowDesktop => return f.add(height(st), |ui, r| ui.p.icon(g::SCREEN, r, 18.5, c.text)),
        Island::Status => {
            let hit_h = (f.h - 6.0).max(24.0);
            f.gap(4.0);
            // `^` background processes circle IMMEDIATELY left of Wi-Fi — ONLY this circle highlights on hover!
            // Weather is strictly shown ONLY on Island::Pill (when user selects Weather/DateWeather) — zero duplicate weather!
            f.add(hit_h, |ui, r| {
                let b = r.center(hit_h, hit_h);
                ui.p.icon(g::UP, b, 16.0, c.text);
                let s = ui.spot(b, tr("In background"), hit_h / 2.0, Act::Toggle(What::Background));
                s.alt = Act::Open(What::Menu(Menu::Bar));
                s.tip = Some(tr("In background").into());
            });
            // Cohesive Quick Settings zone (Wi-Fi + Volume + Battery 60): clickable WITHOUT a split hover highlight box!
            let now = format!("{}, {}", if st.net.name.is_empty() { tr("Not connected") } else { &st.net.name }, percent(st.sound.volume));
            let qs_from = f.x;
            f.gap(8.0);
            f.icon(net_glyph(st), 18.5, if st.net.online { c.text } else { c.dim });
            f.gap(10.0);
            f.icon(volume_glyph(st), 18.5, if st.sound.muted { c.dim } else { c.text });
            let headphones = st.sound.devices.iter().any(|d| d.id == st.sound.device && d.headphones)
                || st.net.devices.iter().any(|d| d.connected);
            if headphones {
                f.gap(8.0);
                f.icon(g::HEADPHONES, 17.5, c.text);
            }
            if st.caffeine.active {
                f.gap(8.0);
                f.icon(g::COFFEE, 16.5, c.warn);
            }
            if let Some(b) = &st.battery {
                f.gap(10.0);
                let low = b.percent <= 15 && !b.plugged;
                let text_col = if b.charging {
                    c.good
                } else if low {
                    c.bad
                } else {
                    c.text
                };
                f.add(28.0, |ui, r| {
                    draw_battery_pill(ui.p, &c, b, rect(r.x, r.cy() - 7.0, 28.0, 14.0));
                });
                f.gap(6.0);
                f.sized(&b.percent.to_string(), "88", 14.0, 700, text_col);
            }
            f.gap(12.0);
            let qs_r = rect(qs_from, 3.0, f.x - qs_from, hit_h);
            if let Some(ui) = &mut f.ui {
                let s = ui.spot(qs_r, tr("Quick settings"), hit_h / 2.0, Act::Toggle(What::Quick(Quick::Main)));
                s.glow = None;
                s.alt = Act::Open(What::Menu(Menu::Bar));
                s.detail = now;
            }
            f.gap(2.0);
            return;
        }
        _ => {}
    }
    f.gap(10.0);
    match i {
        Island::Memory => {
            let s = &st.stats;
            let v = if s.mem_total > 0 { s.mem_used as f32 / s.mem_total as f32 } else { 0.0 };
            gauge(f, v, g::MEMORY);
            f.gap(8.0);
            f.sized(&percent(v), "88%", 13.0, 600, c.text);
            f.gap(6.0);
            f.sized(&bytes(s.mem_used), &bytes(s.mem_total), 12.5, 400, c.dim);
        }
        Island::Cpu => {
            let v = st.stats.cpu;
            f.icon(g::CPU, 15.0, c.dim);
            f.gap(7.0);
            f.sized(&percent(v), "88%", 13.0, 600, c.text);
            f.gap(8.0);
            f.add(52.0, |ui, r| {
                let mut h: Vec<f32> = st.cpu.iter().copied().collect();
                while h.len() < 30 {
                    h.insert(0, 0.0);
                }
                let pad = (r.h * 0.22).clamp(5.0, 11.0);
                ui.p.chart(rect(r.x, pad, r.w, (r.h - 2.0 * pad).max(10.0)), &h[h.len() - 30..], 1.6, load_color(&c, v), true);
            });
        }
        Island::Disk => {
            let d = st.stats.disks.first().cloned().unwrap_or_default();
            match st.cfg.bar.disk {
                DiskShows::Free => {
                    let v = if d.total > 0 { 1.0 - d.free as f32 / d.total as f32 } else { 0.0 };
                    gauge(f, v, g::DISK);
                    f.gap(8.0);
                    f.text(&bytes(d.free), 13.0, 600, c.text);
                    f.gap(5.0);
                    f.text(tr("free"), 12.5, 400, c.dim);
                }
                DiskShows::Activity => {
                    gauge(f, d.busy, g::DISK);
                    f.gap(8.0);
                    f.sized(&percent(d.busy), "88%", 13.0, 600, c.text);
                }
            }
        }
        Island::Network => {
            for (glyph, v) in [(g::DOWN, st.stats.down), (g::UP, st.stats.up)] {
                f.icon(glyph, 11.5, c.accent);
                f.gap(4.0);
                f.sized(&speed(v), "88.8 MB/s", 12.5, 500, c.text);
                f.gap(if glyph == g::DOWN { 8.0 } else { 0.0 });
            }
        }
        Island::Ai => {
            let items = super::ai::bar_accounts(st);
            let working_n = items.iter().filter(|(_, w, _)| *w).count();
            let any_working = st.ai_any_working || working_n > 0;
            let icon_s = (f.h - 18.0).clamp(16.0, 20.0);
            let orbit_s = (icon_s + 10.0).min(f.h - 6.0);

            if items.is_empty() {
                f.add(icon_s + 2.0, |ui, r| {
                    draw_brand(ui.p, r.center(icon_s, icon_s), Brand::Antigravity);
                });
                f.gap(7.0);
                f.text(tr("AI"), 13.0, 700, c.text);
            } else {
                for (idx, &(brand, is_work, _)) in items.iter().enumerate() {
                    if idx > 0 {
                        f.gap(5.0);
                    }
                    let b_col = brand_color(brand);
                    let slot_w = if is_work { orbit_s } else { icon_s + 2.0 };
                    f.add(slot_w, |ui, r| {
                        if is_work {
                            let ring_r = r.center(orbit_s, orbit_s);
                            ui.ai_orbit_ring(format!("bar:ai:orb:{idx}"), ring_r, b_col, true);
                            if brand == Brand::Copilot {
                                draw_brand(ui.p, ring_r.center(icon_s - 2.0, icon_s - 2.0), brand);
                            } else {
                                draw_app_brand(ui.p, st, ring_r.center(icon_s - 2.0, icon_s - 2.0), brand);
                            }
                        } else if brand == Brand::Copilot {
                            draw_brand(ui.p, r.center(icon_s, icon_s), brand);
                        } else {
                            draw_app_brand(ui.p, st, r.center(icon_s, icon_s), brand);
                        }
                    });
                }
                if any_working {
                    f.gap(7.0);
                    let accent = items
                        .iter()
                        .find(|(_, w, _)| *w)
                        .map(|(b, _, _)| brand_color(*b))
                        .unwrap_or(c.accent);
                    f.add(20.0, |ui, r| {
                        ui.ai_thinking_dots("bar:ai:dots", r.center(20.0, 10.0), accent, true);
                    });
                    if working_n > 1 {
                        f.gap(5.0);
                        f.text(&working_n.to_string(), 12.5, 700, accent);
                    }
                } else if let Some(pct) = items
                    .iter()
                    .filter_map(|(_, _, p)| *p)
                    .min_by(|a, b| a.total_cmp(b))
                {
                    let pct_s = percent(pct);
                    let bh = (f.h - 20.0).clamp(18.0, 22.0);
                    let bw = (f.sh.measure(&pct_s, 11.2, 700, None).0.ceil() + 14.0).max(38.0);
                    f.gap(7.0);
                    f.add(bw, |ui, r| {
                        let pill = r.center(bw, bh);
                        ui.p.fill(pill, bh * 0.5, c.track);
                        ui.center(&pct_s, pill, 11.2, 700, c.text);
                    });
                }
            }
        }
        Island::Github => {
            let today = st.github.iter().find(|d| d.0 == day).map_or(0, |d| d.2);
            f.icon(g::CODE, 14.0, c.dim);
            f.gap(8.0);
            f.text(&today.to_string(), 13.0, 600, c.text);
            f.gap(5.0);
            f.text(tr("today"), 12.5, 400, c.dim);
            f.gap(9.0);
            for i in (0..7).rev() {
                let level = st.github.iter().find(|d| d.0 == day.add(-i)).map_or(0, |d| d.1);
                f.add(10.0, |ui, r| ui.p.fill(r.center(10.0, 10.0), 3.0, level_color(&c, level)));
                f.gap(if i > 0 { 3.0 } else { 0.0 });
            }
        }
        Island::ScreenTime => {
            for (id, _) in st.screen.top(day, 3) {
                f.add(20.0, |ui, r| ui.picture(&IconRef::App(id), r.center(20.0, 20.0)));
                f.gap(3.0);
            }
            f.gap(5.0);
            f.text(&span(st.screen.total(day)), 13.0, 600, c.text);
        }
        Island::Wallpaper => {
            f.x = 5.0;
            f.add(74.0, |ui, r| {
                let r = r.inset(0.0, 5.0);
                match &st.wallpaper {
                    Some(b) => ui.p.image(b, r, r.h / 2.0, 1.0),
                    None => ui.p.fill(r, r.h / 2.0, c.track),
                }
            });
            f.gap(5.0);
            return;
        }
        _ => {}
    }
    f.gap(14.0);
}

/// Seconds since 1970 in UTC; the state keeps local time.
pub fn utc(_: &State) -> i64 {
    lumo_platform::util::now()
}
pub fn level_color(c: &Palette, level: u8) -> Color {
    match level {
        0 => c.track,
        n => c.accent.alpha([0.35, 0.55, 0.78, 1.0][(n as usize - 1).min(3)]),
    }
}

fn apps(f: &mut Flow, st: &State, ctx: Ctx) {
    let c = f.c;
    let icon = app_icon_size(st);
    let u_slot = util_slot(st);
    let a_slot = slot(st);
    let hit_h = (f.h - 6.0).max(26.0);
    let hit_r = (hit_h * 0.30).clamp(9.0, 11.5);
    let mark_size = (icon * 0.78).clamp(16.0, 21.0);
    let start_kind = st.cfg.bar.start_icon;
    f.gap(6.0);
    // Smooth left utility group: Windows Start (zero glow), Search, Task View + hairline divider.
    f.add(u_slot, |ui, r| {
        let a = r.center(u_slot - 2.0, hit_h);
        ui.out.sprites.push(Sprite { key: START.into(), r: a.center(mark_size, mark_size), draw: Drawn::Mark(start_kind), magnify: true, delay_ms: 0 });
        let s = ui.spot(a, tr("Start"), hit_r, Act::Toggle(What::Start));
        s.alt = Act::Open(What::Menu(Menu::Power));
        s.pic = Some(START.into());
    });
    if st.cfg.bar.show_search {
        f.add(u_slot, |ui, r| {
            let a = r.center(u_slot - 2.0, hit_h);
            ui.p.icon(g::SEARCH, a, 18.0, c.text.alpha(0.92));
            let s = ui.spot(a, tr("Search"), hit_r, Act::Toggle(What::Start));
            s.tip = Some(tr("Search").into());
        });
    }
    if st.cfg.bar.show_switcher {
        f.add(u_slot, |ui, r| {
            let a = r.center(u_slot - 2.0, hit_h);
            ui.p.icon(g::TASK_VIEW, a, 18.0, c.text.alpha(0.92));
            let s = ui.spot(a, tr("Switch windows"), hit_r, Act::OpenSwitcher);
            s.tip = Some(tr("Switch windows").into());
        });
    }
    if st.cfg.bar.show_clips {
        f.add(u_slot, |ui, r| {
            let a = r.center(u_slot - 2.0, hit_h);
            ui.p.icon(g::CLIPBOARD, a, 17.5, c.text.alpha(0.92));
            let s = ui.spot(a, tr("Clipboard"), hit_r, Act::Toggle(What::Clips));
            s.tip = Some(tr("Clipboard").into());
        });
    }
    f.add(12.0, |ui, r| {
        let dh = (r.h - 22.0).max(12.0);
        ui.p.fill(rect(r.cx() - 0.5, r.cy() - dh / 2.0, 1.0, dh), 0.5, if c.dark { Color::WHITE.alpha(0.16) } else { c.line });
    });
    let active_dot = match st.cfg.bar.indicator {
        Indicator::Blue | Indicator::Accent => c.accent,
        Indicator::White => c.text,
    };
    let active_tile = if c.dark { Color::WHITE.alpha(0.10) } else { Color::BLACK.alpha(0.075) };
    let tasks = st.tasks_on(ctx.monitor);
    let (visible, overflow) = partition_app_entries(st, ctx.monitor, ctx.apps);
    let any_overflow = !overflow.is_empty();
    let overflow_alert = overflow.iter().any(|e| match e {
        AppBarEntry::App(t) => st.alert(t),
        AppBarEntry::Group { alert, .. } => *alert,
    });

    for entry in visible {
        match entry {
            AppBarEntry::Group { id: gid, name: gname, members, expanded, any_active, any_running, .. } => {
                if expanded {
                    // Smooth inline unfolded group capsule inside `Island::Apps`.
                    let grp_w = (members.len() as f32 * a_slot) + 28.0;
                    let gid_outer = gid.clone();
                    f.add(grp_w, |ui, r| {
                        let cap = r.center(grp_w - 4.0, hit_h);
                        ui.p.fill(cap, hit_r + 2.0, c.card);
                        ui.p.stroke(cap, hit_r + 2.0, 1.0, c.accent.alpha(0.45));
                        let mut inner = cap.inset(4.0, 0.0);
                        let fold_r = inner.cut_left(22.0).center(20.0, 20.0);
                        ui.p.icon(g::LEFT, fold_r, 12.5, c.dim);
                        ui.spot(fold_r, &gname, 10.0, Act::BarGroupOpen(gid_outer.clone())).tip = Some(gname.clone());
                        for app_id in &members {
                            let cell = inner.cut_left(a_slot);
                            let aname = st.app_name(app_id);
                            let m_task = tasks.iter().find(|x| x.id == *app_id);
                            let on = m_task.is_some_and(|x| x.windows.contains(&st.active));
                            if on {
                                ui.p.fill(cell.inset(2.0, 3.0), hit_r - 1.0, active_tile);
                            }
                            let s = ui.spot(cell, &aname, hit_r - 1.0, Act::App(app_id.clone()));
                            s.alt = Act::Open(What::Menu(Menu::App(app_id.clone())));
                            s.tip = Some(aname.clone());
                            s.drag = Some(app_id.clone());
                            s.pic = s.drag.clone();
                            let ir = rect(cell.cx() - icon / 2.0, cell.cy() - icon / 2.0 - 1.5, icon, icon);
                            let key = st.cfg.bar.icons.get(app_id).unwrap_or(app_id);
                            let draw = match ui.st.icon(key) {
                                Some(b) => Drawn::Icon(b, 1.0),
                                None => Drawn::Letter(aname),
                            };
                            ui.out.sprites.push(Sprite { key: app_id.clone(), r: ir, draw, magnify: true, delay_ms: 0 });
                        }
                    });
                } else {
                    let member_ids: Vec<String> = members.iter().take(4).cloned().collect();
                    let drop_here = st.group_drop_target.as_deref().is_some_and(|tgt| tgt == gid || members.iter().any(|id| id == tgt));
                    f.add(a_slot, |ui, r| {
                        let hit = r.center((a_slot - 2.0).max(28.0), hit_h);
                        let box_s = (icon + 5.0).clamp(24.0, hit_h - 6.0);
                        let box_r = rect(r.cx() - box_s / 2.0, r.cy() - box_s / 2.0 - 1.0, box_s, box_s);
                        st.group_icon_rects.borrow_mut().insert(gid.clone(), box_r);
                        ui.p.fill(box_r, 8.0, if any_active { active_tile } else { c.well });
                        ui.p.stroke(
                            box_r,
                            8.0,
                            if drop_here { 1.5 } else { 1.0 },
                            if drop_here { c.accent } else { c.line },
                        );
                        // Crisp 2×2 mini-icon grid inside the folder tile.
                        let pad = 3.0;
                        let gap = 2.0;
                        let mini = ((box_s - pad * 2.0 - gap) / 2.0).max(6.0);
                        for (idx, mid) in member_ids.iter().enumerate() {
                            let col = (idx % 2) as f32;
                            let row = (idx / 2) as f32;
                            let mr = rect(box_r.x + pad + col * (mini + gap), box_r.y + pad + row * (mini + gap), mini, mini);
                            let key = st.cfg.bar.icons.get(mid).unwrap_or(mid);
                            ui.picture(&IconRef::App(key.clone()), mr);
                        }
                        let s = ui.spot(hit, &gname, hit_r, Act::BarGroupOpen(gid.clone()));
                        s.alt = Act::Open(What::Menu(Menu::BarGroup(gid.clone())));
                        s.tip = Some(gname.clone());
                        s.drag = Some(format!("group:{gid}"));
                        if any_running {
                            let w = if any_active { 14.0 } else { 6.0 };
                            ui.out.sprites.push(Sprite {
                                key: format!("dot:grp:{gid}"),
                                r: rect(r.cx() - w / 2.0, r.bottom() - 4.8, w, 2.8),
                                draw: Drawn::Dot(if any_active { active_dot } else { c.faint }),
                                magnify: false,
                                delay_ms: 0,
                            });
                        }
                    });
                }
            }
            AppBarEntry::App(t) => {
                f.add(a_slot, |ui, r| {
                    let name = st.app_name(&t.id);
                    let on = t.windows.contains(&st.active);
                    let alert = st.alert(&t);
                    let drop_here = st.group_drop_target.as_deref() == Some(t.id.as_str());
                    let open = if t.windows.is_empty() { String::new() } else { format!(", {}", plural(t.windows.len() as u64, "window", "windows")) };
                    let hit = r.center((a_slot - 2.0).max(28.0), hit_h);
                    let dom_col = (c.color_theme != lumo_core::color::ColorTheme::Monochrome)
                        .then(|| st.icon_color_for_app(&t.id))
                        .flatten();
                    if drop_here {
                        ui.p.fill(hit, hit_r, c.accent.alpha(if c.dark { 0.20 } else { 0.14 }));
                        ui.p.stroke(hit, hit_r, 1.5, c.accent);
                    } else if on {
                        let tile_col = dom_col.map_or(active_tile, |col| col.alpha(if c.dark { 0.22 } else { 0.14 }));
                        ui.p.fill(hit, hit_r, tile_col);
                    }
                    let s = ui.spot(hit, &format!("{name}{open}"), hit_r, Act::App(t.id.clone()));
                    s.alt = Act::Open(What::Menu(Menu::App(t.id.clone())));
                    s.tip = Some(name.clone());
                    s.drag = Some(t.id.clone());
                    s.pic = s.drag.clone();
                    let icon_r = rect(r.cx() - icon / 2.0, r.cy() - icon / 2.0 - 1.5, icon, icon);
                    let key = st.cfg.bar.icons.get(&t.id).unwrap_or(&t.id);
                    let draw = match ui.st.icon(key) {
                        Some(b) => Drawn::Icon(b, 1.0),
                        None => Drawn::Letter(name),
                    };
                    ui.out.sprites.push(Sprite { key: t.id.clone(), r: icon_r, draw, magnify: true, delay_ms: 0 });
                    if !t.windows.is_empty() {
                        let w = if on {
                            15.0
                        } else if t.windows.len() > 1 {
                            7.0
                        } else {
                            4.0
                        };
                        let col = if alert {
                            c.warn
                        } else if on {
                            if st.cfg.bar.indicator == Indicator::Accent {
                                dom_col.unwrap_or(active_dot)
                            } else {
                                active_dot
                            }
                        } else {
                            c.faint
                        };
                        ui.out.sprites.push(Sprite {
                            key: format!("dot:{}", t.id),
                            r: rect(r.cx() - w / 2.0, r.bottom() - 4.8, w, 2.8),
                            draw: Drawn::Dot(col),
                            magnify: false,
                            delay_ms: 0,
                        });
                    }
                });
            }
        }
    }
    if any_overflow {
        f.add(a_slot, |ui, r| {
            ui.p.icon(g::MORE, r, 15.0, if overflow_alert { c.warn } else { c.dim });
            ui.spot(r.center((a_slot - 2.0).max(28.0), hit_h), tr("More apps"), hit_r, Act::Toggle(What::Widget(Island::Apps)));
        });
    }
    f.gap(6.0);
}

/// Top-level taskbar entry shared by `bar::apps`, `layout::islands`, and `widgets::draw(Island::Apps)`
/// so visible and overflow (`...`) counts can never drift apart.
#[derive(Clone, Debug)]
pub enum AppBarEntry {
    App(lumo_core::tasks::Task),
    Group {
        id: String,
        name: String,
        members: Vec<String>,
        expanded: bool,
        any_active: bool,
        any_running: bool,
        alert: bool,
    },
}

fn collect_app_entries(st: &State, monitor: isize) -> Vec<AppBarEntry> {
    let tasks = st.tasks_on(monitor);
    let mut emitted_groups: Vec<&str> = Vec::new();
    let mut entries = Vec::with_capacity(tasks.len());
    for t in &tasks {
        if let Some(grp) = st.cfg.bar.group_for_app(&t.id) {
            if emitted_groups.contains(&grp.id.as_str()) {
                continue;
            }
            emitted_groups.push(grp.id.as_str());
            let expanded = st.cfg.bar.group_open == lumo_core::config::GroupOpen::Inline
                && st.expanded_bar_group.as_deref() == Some(grp.id.as_str());
            let any_active = grp.apps.iter().any(|id| tasks.iter().any(|x| x.id == *id && x.windows.contains(&st.active)));
            let any_running = grp.apps.iter().any(|id| tasks.iter().any(|x| x.id == *id && !x.windows.is_empty()));
            let alert = grp.apps.iter().any(|id| tasks.iter().any(|x| x.id == *id && st.alert(x)));
            let name = if grp.name.trim().is_empty() { tr("Group").to_string() } else { grp.name.clone() };
            entries.push(AppBarEntry::Group {
                id: grp.id.clone(),
                name,
                members: grp.apps.clone(),
                expanded,
                any_active,
                any_running,
                alert,
            });
        } else {
            entries.push(AppBarEntry::App(t.clone()));
        }
    }
    entries
}

/// Exact number of top-level icon slots occupied by `Island::Apps` (collapsed group = 1,
/// inline-expanded group = `members.len()`, ungrouped app = 1).
pub fn app_bar_slot_count(st: &State, monitor: isize) -> usize {
    collect_app_entries(st, monitor)
        .into_iter()
        .map(|e| match e {
            AppBarEntry::Group { expanded: true, members, .. } => members.len(),
            AppBarEntry::Group { .. } | AppBarEntry::App(_) => 1,
        })
        .sum()
}

/// Partition taskbar entries into `(visible, overflow)` using the exact same slot budget
/// everywhere (`bar::apps`, `widgets::size/draw`, `overlay::refresh`, `app::refresh`).
pub fn partition_app_entries(st: &State, monitor: isize, max_slots: usize) -> (Vec<AppBarEntry>, Vec<AppBarEntry>) {
    let mut visible = Vec::new();
    let mut overflow = Vec::new();
    let mut slots_drawn = 0usize;
    for entry in collect_app_entries(st, monitor) {
        let cost = match &entry {
            AppBarEntry::Group { expanded: true, members, .. } => members.len(),
            AppBarEntry::Group { .. } | AppBarEntry::App(_) => 1,
        };
        if slots_drawn + cost <= max_slots {
            slots_drawn += cost;
            visible.push(entry);
        } else {
            overflow.push(entry);
        }
    }
    (visible, overflow)
}

/// What an agent is up to.
pub fn doing(p: Phase) -> &'static str {
    match p {
        Phase::Question => tr("Waiting for your answer"),
        Phase::Approval => tr("Waiting for your permission"),
        Phase::Failed => tr("Stopped by an error"),
        Phase::Done => tr("Finished"),
        Phase::Working | Phase::Idle => tr("At work"),
    }
}
pub fn greeting(st: &State) -> String {
    let hour = (minutes(st.now) / 60).rem_euclid(24);
    let hello = tr(lumo_core::date::greeting_key(hour));
    let name = if st.cfg.general.name.is_empty() { st.user.split(' ').next().unwrap_or("") } else { &st.cfg.general.name };
    if name.is_empty() {
        hello.into()
    } else {
        format!("{hello}, {name}")
    }
}
/// The colour of the album cover, if that is wanted and there is one.
pub fn music_color(st: &State) -> Color {
    st.cover.as_ref().and_then(|c| c.2).filter(|_| st.cfg.look.album_colour).unwrap_or(st.pal.accent)
}

/// Where the picture of a screenshot sits in the pill.
pub fn shot_place(st: &State) -> Option<Rect> {
    let p = st.stash.get(st.shot?.id)?.picture?;
    let sh = shot_h(st);
    let w = (sh * p.w as f32 / p.h.max(1) as f32).clamp(sh, 58.0).round();
    Some(rect(SHOT_GAP, (height(st) - sh) / 2.0, w, sh))
}

fn pill(f: &mut Flow, st: &State) {
    let c = f.c;
    match st.pill() {
        Pill::Idle => match st.cfg.bar.idle {
            PillIdle::Date => {
                f.gap(18.0);
                f.text(&capital(&long_date(Date::of(st.now))), 13.5, 700, c.text);
                f.gap(18.0);
            }
            PillIdle::Weather => {
                f.gap(16.0);
                if let Some(cw) = &st.current_weather {
                    f.icon(sky_glyph(cw.sky, cw.day), 17.5, c.text);
                    f.gap(6.0);
                    f.text(&degrees(st, cw.temp_c), 13.5, 700, c.text);
                    f.gap(7.0);
                    f.text(tr(cw.condition), 12.5, 500, c.dim);
                } else if let Some(w) = &st.weather {
                    f.icon(sky_glyph(w.sky, w.day), 17.5, c.text);
                    f.gap(6.0);
                    f.text(&degrees(st, w.temp), 13.5, 700, c.text);
                } else {
                    f.text(&capital(&long_date(Date::of(st.now))), 13.5, 700, c.text);
                }
                f.gap(16.0);
            }
            PillIdle::DateWeather => {
                f.gap(16.0);
                f.text(&capital(&long_date(Date::of(st.now))), 13.5, 700, c.text);
                if let Some(cw) = &st.current_weather {
                    f.gap(10.0);
                    f.icon(sky_glyph(cw.sky, cw.day), 16.5, c.dim);
                    f.gap(4.0);
                    f.text(&degrees(st, cw.temp_c), 13.0, 700, c.text);
                } else if let Some(w) = &st.weather {
                    f.gap(10.0);
                    f.icon(sky_glyph(w.sky, w.day), 16.5, c.dim);
                    f.gap(4.0);
                    f.text(&degrees(st, w.temp), 13.0, 700, c.text);
                }
                f.gap(16.0);
            }
            PillIdle::Greeting => {
                f.gap(16.0);
                f.add(7.0, |ui, r| ui.p.circle(r.cx(), r.cy(), 3.2, c.accent));
                f.gap(8.0);
                f.text(&greeting(st), 13.5, 700, c.text);
                f.gap(18.0);
            }
            PillIdle::Nothing => {
                f.gap(16.0);
                f.icon(g::HOME, 17.0, c.dim);
                f.gap(16.0);
            }
        },
        Pill::Agents => {
            let list = st.busy_agents();
            let Some(a) = list.first() else { return };
            let waits = a.phase.waits();
            let icon_s = (f.h - 14.0).clamp(18.0, 26.0);
            f.gap(12.0);
            f.add(icon_s, |ui, r| match st.t3() {
                Some(a) => ui.picture(&IconRef::App(a.id.clone()), r.center(icon_s, icon_s)),
                None => ui.p.icon(g::CODE, r, 15.0, c.dim),
            });
            f.gap(9.0);
            let n = list.len() as u64;
            let title = match n {
                1 => a.title.clone(),
                _ if waits => plural(n, "agent waits for you", "agents wait for you"),
                _ => plural(n, "agent at work", "agents at work"),
            };
            let w = f.sh.measure(&title, 12.5, 600, None).0.ceil() + 2.0;
            f.add(w.clamp(60.0, 230.0), |ui, r| {
                if n > 1 || r.h < 34.0 {
                    return ui.text(&title, r, 12.5, 600, if waits { c.warn } else { c.text });
                }
                let y0 = (r.cy() - 15.5).max(1.0);
                ui.text(&title, rect(r.x, y0, r.w, 16.0), 12.5, 600, c.text);
                ui.text(doing(a.phase), rect(r.x, y0 + 15.5, r.w, 15.0), 11.0, 400, if waits { c.warn } else { c.dim });
            });
            f.gap(16.0);
        }
        Pill::Media => {
            let Some(t) = &st.track else { return };
            let art = (f.h - 12.0).clamp(22.0, 28.0);
            f.gap(7.0);
            f.add(art, |ui, r| {
                let r = r.center(art, art);
                match &st.cover {
                    Some(k) => ui.p.image(&k.1, r, 6.5, 1.0),
                    None => ui.picture(&IconRef::App(t.app.clone()), r),
                }
            });
            f.gap(8.0);
            let tw = f.sh.measure(&t.title, 12.5, 600, None).0.ceil();
            let aw = if t.artist.is_empty() { 0.0 } else { f.sh.measure(&t.artist, 12.0, 400, None).0.ceil() + 6.0 };
            let shown = (tw + aw + 2.0).clamp(60.0, 196.0);
            f.add(shown, |ui, r| {
                let title_w = tw.min(r.w);
                let style = Ui::style(12.5, 600, c.text, Align::Left);
                if tw > r.w && st.cfg.look.marquee && st.cfg.look.animations {
                    ui.out.marquee = Some((r, t.title.clone(), style));
                } else {
                    ui.p.text(&t.title, rect(r.x, r.y, title_w, r.h), style);
                    let rem = r.w - title_w - 6.0;
                    if !t.artist.is_empty() && rem > 28.0 {
                        ui.text(&t.artist, rect(r.x + title_w + 6.0, r.y, rem, r.h), 12.0, 400, c.dim);
                    }
                }
            });
            f.gap(10.0);
            f.add(24.0, |ui, r| ui.out.wave = Some((r.center(24.0, 16.0), music_color(st))));
            f.gap(12.0);
        }
        Pill::Call => activity_island(f, st),
        Pill::Timer => {
            let Some(t) = &st.timer else { return };
            let left = t.left().as_secs_f32();
            f.gap(10.0);
            f.add(26.0, |ui, r| {
                ui.p.ring(r.cx(), r.cy(), 11.0, 2.8, left / t.total.max(1) as f32, c.warn, c.track);
                ui.p.icon(if t.focus { g::FOCUS } else { g::TIMER }, r, 10.5, c.warn);
            });
            f.gap(9.0);
            f.sized(&countdown(left.ceil() as i64), &countdown(t.total), 14.5, 600, c.text);
            f.gap(8.0);
            f.text(
                if t.paused.is_some() {
                    tr("Paused")
                } else if t.focus {
                    tr("Focus")
                } else {
                    tr("Timer")
                },
                12.0,
                400,
                c.dim,
            );
            f.gap(8.0);
            f.add(28.0, |ui, r| {
                let r = r.center(28.0, 28.0);
                let (gl, l) = if t.paused.is_some() { (g::PLAY, tr("Resume")) } else { (g::PAUSE, tr("Pause")) };
                ui.icon_button(r, gl, l, Act::TimerPause);
            });
            f.gap(4.0);
            f.add(28.0, |ui, r| {
                let b = r.center(26.0, 26.0);
                ui.p.circle(b.cx(), b.cy(), 13.0, c.track);
                ui.p.icon(g::CLOSE, b, 13.0, c.text);
                ui.spot(b, tr("Cancel timer"), 13.0, Act::TimerCancel).tip = Some(tr("Cancel timer").into());
            });
            f.gap(8.0);
        }
        Pill::Toast => {
            let Some(toast) = st.toast.clone() else { return };
            let (w, _) = toast_size(st);
            f.add(w, |ui, a| draw_toast_card(ui, a, &toast));
        }
        Pill::Undo => {
            let Some(u) = st.active_undo() else { return };
            let btn_lbl = tr("Undo");
            let btn_h = (f.h - 14.0).clamp(24.0, 28.0);
            let close_s = (f.h - 16.0).clamp(22.0, 26.0);
            let btn_tw = f.sh.measure(btn_lbl, 12.0, 700, None).0.ceil();
            let btn_w = (14.0 + 5.0 + btn_tw + 22.0).max(74.0);
            let lbl_w = f.sh.measure(&u.label, 12.8, 700, None).0.ceil().min(190.0) + 2.0;

            f.gap(13.0);
            f.icon(g::DELETE, 15.5, c.dim);
            f.gap(8.0);
            f.add(lbl_w, |ui, r| {
                ui.text(&u.label, r, 12.8, 700, c.text);
            });
            f.gap(11.0);
            f.add(btn_w, |ui, r| {
                let b = r.center(btn_w, btn_h);
                ui.p.fill(b, btn_h * 0.5, c.accent);
                let content_w = (14.0 + 5.0 + btn_tw).min(b.w - 12.0);
                let mut inner = b.center(content_w, 16.0);
                ui.p.icon(g::UNDO, inner.cut_left(14.0), 13.5, c.on_accent);
                inner.cut_left(5.0);
                ui.text(btn_lbl, inner, 12.0, 700, c.on_accent);
                ui.spot(b, btn_lbl, btn_h * 0.5, Act::UndoDelete).tip = Some(format!("{btn_lbl} (Ctrl+Z)"));
            });
            f.gap(6.0);
            f.add(close_s, |ui, r| {
                let b = r.center(close_s, close_s);
                ui.p.circle(b.cx(), b.cy(), close_s * 0.5, c.track);
                ui.p.icon(g::CLOSE, b, 12.0, c.dim);
                ui.spot(b, tr("Dismiss"), close_s * 0.5, Act::UndoDismiss).tip = Some(tr("Dismiss").into());
            });
            f.gap(8.0);
        }
        Pill::Transfer => {
            let Some(t) = st.active_transfer().cloned() else { return };
            let name = t.name.clone();
            let path_s = t.path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            if t.completed {
                let open_lbl = tr("Open");
                let open_tw = f.sh.measure(open_lbl, 11.4, 700, None).0.ceil();
                let open_w = (open_tw + 20.0).max(52.0);
                let btn_h = (f.h - 16.0).clamp(22.0, 26.0);
                let nw = f.sh.measure(&name, 12.2, 700, None).0.ceil().clamp(58.0, 144.0) + 2.0;

                f.gap(12.0);
                f.add(20.0, |ui, r| {
                    let dot = r.center(20.0, 20.0);
                    ui.p.circle(dot.cx(), dot.cy(), 10.0, c.good.alpha(if c.dark { 0.20 } else { 0.14 }));
                    ui.p.icon(g::CHECK, dot, 11.5, c.good);
                });
                f.gap(8.0);
                f.add(nw, |ui, r| {
                    ui.text(&super::ai::fit_line(ui, &name, r.w, 12.2, 700), r, 12.2, 700, c.text);
                });
                f.gap(9.0);
                if !path_s.is_empty() {
                    let p_open = path_s.clone();
                    f.add(open_w, |ui, r| {
                        let b = r.center(open_w, btn_h);
                        ui.p.fill(b, btn_h * 0.5, c.good);
                        ui.center(open_lbl, b, 11.4, 700, ink_on(c.good));
                        ui.spot(b, open_lbl, btn_h * 0.5, Act::TransferOpen(p_open.clone()));
                    });
                    f.gap(5.0);
                    let p_rev = path_s.clone();
                    f.add(btn_h, |ui, r| {
                        let b = r.center(btn_h, btn_h);
                        ui.p.circle(b.cx(), b.cy(), btn_h * 0.5, c.track);
                        ui.p.icon(g::FOLDER, b, 12.5, c.text);
                        ui.spot(b, tr("Show in folder"), btn_h * 0.5, Act::TransferReveal(p_rev.clone()))
                            .tip = Some(tr("Show in folder").into());
                    });
                    f.gap(5.0);
                }
                f.add(btn_h, |ui, r| {
                    let b = r.center(btn_h, btn_h);
                    ui.p.circle(b.cx(), b.cy(), btn_h * 0.5, c.track);
                    ui.p.icon(g::CLOSE, b, 11.5, c.dim);
                    ui.spot(b, tr("Dismiss"), btn_h * 0.5, Act::TransferDismiss)
                        .tip = Some(tr("Dismiss").into());
                });
                f.gap(8.0);
            } else {
                let speed_lbl = if t.speed_bps >= 1_048_576 {
                    format!("{:.1} MB/s", t.speed_bps as f64 / 1_048_576.0)
                } else if t.speed_bps >= 1024 {
                    format!("{} KB/s", t.speed_bps / 1024)
                } else if let Some(p) = t.pct {
                    format!("{}%", (p * 100.0).round() as u32)
                } else {
                    tr("Downloading").to_string()
                };
                let pct_txt = t.pct.map(|p| format!("{}%", (p * 100.0).round() as u32));
                let meta_lbl = match &pct_txt {
                    Some(p) if t.speed_bps >= 1024 => format!("{p} · {speed_lbl}"),
                    _ => speed_lbl,
                };
                let nw = f.sh.measure(&name, 12.0, 700, None).0.ceil().clamp(72.0, 142.0);
                let mw = f.sh.measure(&meta_lbl, 11.0, 600, None).0.ceil() + 4.0;
                let col_w = (nw + 8.0 + mw).clamp(156.0, 224.0);
                let prog = t.pct.unwrap_or(-1.0);
                let id_key = format!("bar:xfer:{}", t.id);

                f.gap(12.0);
                f.icon(g::TRANSFER, 15.5, c.accent);
                f.gap(8.0);
                f.add(col_w, |ui, r| {
                    let top_r = rect(r.x, r.y + 4.0, r.w, 17.0);
                    let m_w = ui.p.measure(&meta_lbl, 11.0, 600).ceil() + 4.0;
                    let name_w = (top_r.w - m_w - 6.0).max(40.0);
                    ui.text(&super::ai::fit_line(ui, &name, name_w, 12.0, 700), rect(top_r.x, top_r.y, name_w, top_r.h), 12.0, 700, c.text);
                    ui.right(&meta_lbl, rect(top_r.right() - m_w, top_r.y, m_w, top_r.h), 11.0, 600, c.dim);
                    let wave_r = rect(r.x, r.bottom() - 15.0, r.w, 11.0);
                    ui.wavy_progress(id_key.clone(), wave_r, prog, c.accent, c.track, true);
                });
                f.gap(12.0);
            }
        }
        Pill::Shelf => {
            if let Some((ref name, done, total)) = st.drop.incoming {
                let frac = if total > 0 { (done as f32 / total as f32).clamp(0.0, 1.0) } else { -1.0 };
                let pct = if total > 0 { format!("{}%", (frac * 100.0).round() as u32) } else { "…".into() };
                let short_name = if name.chars().count() > 16 {
                    format!("{}…", name.chars().take(15).collect::<String>().trim_end())
                } else {
                    name.clone()
                };
                let label = match st.drop.batch {
                    Some((idx, cnt)) if cnt > 1 => format!("{idx}/{cnt} · {short_name}"),
                    _ => short_name,
                };
                f.gap(11.0);
                f.icon(g::MOBILE, 16.0, c.accent);
                f.gap(7.0);
                f.text(&label, 12.2, 700, c.text);
                f.gap(8.0);
                f.add(76.0, |ui, r| {
                    let wr = rect(r.x, r.cy() - 7.0, r.w, 14.0);
                    ui.wavy_progress("pill:drop:wave", wr, frac, c.accent, c.track, true);
                });
                f.gap(7.0);
                f.sized(&pct, "100%", 12.2, 700, c.text);
                f.gap(12.0);
            } else if st.drag_over_shelf {
                let lbl = tr("Drop on Shelf");
                let lw = f.sh.measure(lbl, 13.0, 700, None).0.ceil();
                let total = 14.0 + 18.0 + 8.0 + lw + 16.0;
                f.add(total, |ui, r| {
                    let pill_r = r.inset(1.0, 1.0);
                    let rad = pill_r.h * 0.5;
                    ui.p.fill(pill_r, rad, c.accent.alpha(if c.dark { 0.24 } else { 0.16 }));
                    ui.p.stroke(pill_r, rad, 1.6, c.accent);
                    let mut inner = pill_r.inset(13.0, 0.0);
                    ui.p.icon(g::SHELF, inner.cut_left(18.0), 17.0, c.accent);
                    inner.cut_left(8.0);
                    ui.text(lbl, inner, 13.0, 700, c.accent);
                });
            } else if let Some((ref msg, until)) = st.drop.last_received {
                if until > std::time::Instant::now() {
                    let recv_prefix = format!("{} ", tr("Received"));
                    let formatted = if let Some(fname) = msg.strip_prefix(&recv_prefix) {
                        let short = if fname.chars().count() > 20 {
                            format!("{}…", fname.chars().take(19).collect::<String>().trim_end())
                        } else {
                            fname.to_string()
                        };
                        format!("{} · {short}", tr("Received"))
                    } else if msg.chars().count() > 28 {
                        format!("{}…", msg.chars().take(27).collect::<String>().trim_end())
                    } else {
                        msg.clone()
                    };
                    let thumb = st
                        .shelf
                        .first()
                        .filter(|it| msg.contains(&it.name))
                        .and_then(|it| it.path.as_ref())
                        .and_then(|p| st.shelf_icon(&p.to_string_lossy()));
                    f.gap(10.0);
                    if let Some(bmp) = thumb {
                        let sz = (f.h - 12.0).clamp(20.0, 26.0);
                        f.add(sz + 2.0, |ui, r| {
                            let ir = r.center(sz, sz);
                            ui.p.image(&bmp, ir, 6.0, 1.0);
                            ui.p.stroke(ir, 6.0, 1.0, c.line);
                            let badge = rect(ir.right() - 9.0, ir.bottom() - 9.0, 11.0, 11.0);
                            ui.p.circle(badge.cx(), badge.cy(), 5.5, c.good);
                            ui.p.icon(g::CHECK, badge, 7.5, ink_on(c.good));
                        });
                    } else {
                        f.add(20.0, |ui, r| {
                            let cr = r.center(20.0, 20.0);
                            ui.p.circle(cr.cx(), cr.cy(), 10.0, c.good.alpha(if c.dark { 0.22 } else { 0.16 }));
                            ui.p.icon(g::CHECK, cr, 13.0, c.good);
                        });
                    }
                    f.gap(8.0);
                    f.text(&formatted, 12.4, 700, c.text);
                    f.gap(13.0);
                } else {
                    let count = st.shelf.len();
                    let lbl = lumo_core::i18n::plural(count as u64, "file", "files");
                    f.gap(13.0);
                    f.icon(g::SHELF, 17.0, c.accent);
                    f.gap(8.0);
                    f.text(&lbl, 13.0, 700, c.text);
                    f.gap(14.0);
                }
            } else {
                let count = st.shelf.len();
                let lbl = lumo_core::i18n::plural(count as u64, "file", "files");
                f.gap(13.0);
                f.icon(g::SHELF, 17.0, c.accent);
                f.gap(8.0);
                f.text(&lbl, 13.0, 700, c.text);
                f.gap(14.0);
            }
        }
        Pill::Shot => {
            let Some((shot, item, place)) = st.shot.and_then(|s| Some((s, st.stash.get(s.id)?, shot_place(st)?))) else { return };
            let btn = (f.h - 10.0).clamp(26.0, 34.0);
            f.gap(SHOT_GAP);
            f.add(place.w, |ui, r| {
                let r = r.center(place.w, place.h);
                match item.face().and_then(|p| st.icon(&format!("{}{p}", crate::icons::BIG))) {
                    Some(b) if !shot.away => {
                        ui.p.image(&b, r, SHOT_ROUND, 1.0);
                        ui.p.stroke(r, SHOT_ROUND, 1.0, c.line);
                    }
                    _ => ui.p.fill(r, SHOT_ROUND, c.track),
                }
            });
            f.gap(11.0);
            let (title, sub) = (tr("Screenshot saved"), tr("Drag it anywhere"));
            let w = f.sh.measure(title, 13.0, 700, None).0.max(f.sh.measure(sub, 11.0, 500, None).0).ceil() + 2.0;
            f.add(w, |ui, r| {
                if r.h < 34.0 {
                    ui.text(title, r, 13.0, 700, c.text);
                } else {
                    let y0 = (r.cy() - 15.5).max(1.0);
                    ui.text(title, rect(r.x, y0, r.w, 16.5), 13.0, 700, c.text);
                    ui.text(sub, rect(r.x, y0 + 16.0, r.w, 14.5), 11.0, 500, c.dim);
                }
            });
            f.gap(10.0);
            f.add(btn, |ui, r| {
                let b = r.center(btn, btn);
                ui.p.circle(b.cx(), b.cy(), btn / 2.0, c.track);
                ui.p.icon(g::COPY, b, 13.5, c.text);
                ui.spot(b, tr("Copy"), btn / 2.0, Act::ShotCopy(shot.id)).tip = Some(tr("Copy").into());
            });
            f.gap(6.0);
            f.add(btn, |ui, r| {
                let b = r.center(btn, btn);
                ui.p.circle(b.cx(), b.cy(), btn / 2.0, c.track);
                ui.p.icon(g::FOLDER, b, 13.5, c.text);
                ui.spot(b, tr("Show in folder"), btn / 2.0, Act::ShotSave(shot.id)).tip = Some(tr("Show in folder").into());
            });
            f.gap(8.0);
        }
        Pill::Code => {
            let Some(k) = &st.code else { return };
            if k.compact {
                f.gap(14.0);
                f.icon(g::KEY, 13.5, c.good);
                f.gap(8.0);
                f.text(&spaced(&k.digits), 14.5, 600, c.text);
                f.gap(10.0);
                f.add(22.0, |ui, r| {
                    let b = r.center(20.0, 20.0);
                    ui.p.circle(b.cx(), b.cy(), 10.0, c.good);
                    ui.p.icon(g::CHECK, b, 10.5, ink_on(c.good));
                });
                f.gap(12.0);
                return;
            }
            f.add(CODE_SIZE.0, |ui, a| draw_code_card(ui, a, k));
        }
        Pill::AppVolume => {
            let Some(osd) = st.active_app_vol_osd() else { return };
            let v = if osd.muted { 0.0 } else { (osd.level as f32 / 100.0).clamp(0.0, 1.0) };
            let fill_col = match c.pack {
                lumo_core::color::Pack::Graphite | lumo_core::color::Pack::Poster | lumo_core::color::Pack::Glow => c.accent,
                _ => c.text,
            };
            let icon_s = (f.h - 14.0).clamp(20.0, 26.0);
            let app_key = if !osd.app.is_empty() { osd.app.clone() } else { osd.exe.clone() };
            let exe_key = osd.exe.clone();
            let matched = osd.matched_app && !app_key.is_empty();
            let muted = osd.muted;
            let level = osd.level;
            f.gap(11.0);
            f.add(icon_s, |ui, r| {
                let ir = r.center(icon_s, icon_s);
                if matched {
                    let key = st.cfg.bar.icons.get(&app_key).unwrap_or(&app_key);
                    let bmp = st.icon(key).or_else(|| (!exe_key.is_empty()).then(|| st.icon(&exe_key)).flatten());
                    if let Some(b) = bmp {
                        ui.p.image_fit(&b, ir, if muted { 0.48 } else { 1.0 });
                    } else {
                        ui.picture(&IconRef::App(key.clone()), ir);
                    }
                    if muted {
                        let mb = rect(ir.right() - 10.0, ir.bottom() - 10.0, 11.0, 11.0);
                        ui.p.circle(mb.cx(), mb.cy(), 5.5, c.bad);
                        ui.p.icon(g::MUTE, mb, 7.0, Color::WHITE);
                    }
                } else {
                    let gl = if muted || level == 0 {
                        g::MUTE
                    } else if level <= 33 {
                        g::VOLUME[1]
                    } else if level <= 66 {
                        g::VOLUME[2]
                    } else {
                        g::VOLUME[3]
                    };
                    ui.p.icon(gl, ir, 17.5, fill_col);
                }
            });
            f.gap(10.0);
            f.add(136.0, |ui, r| {
                let b = rect(r.x, r.cy() - 4.0, r.w, 8.0);
                ui.p.fill(b, 4.0, c.track);
                let fw = if v <= 0.005 { 0.0 } else { (b.w * v).clamp(8.0, b.w) };
                if fw > 0.0 {
                    ui.out.sprites.push(Sprite {
                        key: format!("pill:appvol:{app_key}"),
                        r: rect(b.x, b.y, fw, b.h),
                        draw: Drawn::Dot(if muted { c.bad } else { fill_col }),
                        magnify: false,
                        delay_ms: 0,
                    });
                }
            });
            f.gap(10.0);
            let num = if muted { "0".to_string() } else { level.to_string() };
            f.sized(&num, "100", 13.5, 700, if muted { c.dim } else { c.text });
            f.gap(14.0);
        }
        Pill::Volume | Pill::Brightness => {
            let is_bright = st.pill() == Pill::Brightness;
            let v = if is_bright {
                st.brightness_level().unwrap_or(0.5).clamp(0.0, 1.0)
            } else if st.sound.muted {
                0.0
            } else {
                st.sound.volume
            };
            let fill_col = match c.pack {
                lumo_core::color::Pack::Graphite | lumo_core::color::Pack::Poster | lumo_core::color::Pack::Glow => c.accent,
                _ => c.text,
            };
            f.gap(15.0);
            f.icon(if is_bright { g::SUN } else { volume_glyph(st) }, 17.5, fill_col);
            f.gap(11.0);
            f.add(136.0, |ui, r| match c.pack {
                lumo_core::color::Pack::Graphite => {
                    let segs = 16usize;
                    let lit = (v * segs as f32).round() as usize;
                    let gap = 2.5;
                    let sw = (r.w - (segs as f32 - 1.0) * gap) / segs as f32;
                    for i in 0..segs {
                        ui.p.fill(rect(r.x + i as f32 * (sw + gap), r.cy() - 5.5, sw, 11.0), 1.5, if i < lit { fill_col } else { c.track });
                    }
                }
                lumo_core::color::Pack::Ink => {
                    let b = rect(r.x, r.cy() - 1.5, r.w, 3.0);
                    ui.p.fill(b, 1.5, c.track);
                    ui.p.fill(rect(b.x, b.y, b.w * v, 3.0), 1.5, c.text);
                    ui.p.circle(b.x + b.w * v, b.cy(), 4.5, c.text);
                }
                _ => {
                    let b = rect(r.x, r.cy() - 3.5, r.w, 7.0);
                    ui.p.fill(b, 3.5, c.track);
                    ui.p.fill(rect(b.x, b.y, (b.w * v).max(if v > 0.0 { 7.0 } else { 0.0 }), b.h), 3.5, fill_col);
                }
            });
            f.gap(11.0);
            f.sized(&percent(v), "100%", 13.0, 700, c.text);
            f.gap(15.0);
        }
        Pill::Update => {
            match st.update.stage {
                Stage::Fetching(v) => {
                    let frac = v.clamp(0.0, 1.0);
                    let pct = percent(frac);
                    f.gap(13.0);
                    f.icon(g::CLOUD_DOWNLOAD, 17.0, c.accent);
                    f.gap(8.0);
                    f.text(tr("Update"), 12.8, 700, c.text);
                    f.gap(10.0);
                    f.add(108.0, |ui, r| {
                        let wr = rect(r.x, r.cy() - 7.0, r.w, 14.0);
                        ui.wavy_progress("pill:update:wave", wr, frac, c.accent, c.track, true);
                    });
                    f.gap(9.0);
                    f.sized(&pct, "100%", 12.5, 700, c.text);
                    f.gap(14.0);
                }
                Stage::Ready => {
                    f.gap(13.0);
                    f.icon(g::CHECK, 17.0, c.good);
                    f.gap(8.0);
                    f.text(tr("Starting it"), 12.8, 700, c.text);
                    f.gap(10.0);
                    f.add(76.0, |ui, r| {
                        let wr = rect(r.x, r.cy() - 7.0, r.w, 14.0);
                        ui.wavy_progress("pill:update:ready", wr, -1.0, c.good, c.track, true);
                    });
                    f.gap(14.0);
                }
                _ => {
                    let Some(rel) = st.update.newer() else { return };
                    let ver = format!("v{}", rel.version);
                    let lbl = tr("Update {}").replace("{}", &ver);
                    let act_lbl = tr("Update");
                    let act_w = (f.sh.measure(act_lbl, 12.0, 700, None).0.ceil() + 22.0).max(66.0);
                    let btn_h = (f.h - 14.0).clamp(24.0, 28.0);
                    let close_s = (f.h - 16.0).clamp(22.0, 26.0);
                    f.gap(12.0);
                    f.icon(g::CLOUD_DOWNLOAD, 17.5, c.accent);
                    f.gap(8.0);
                    f.text(&lbl, 13.0, 700, c.text);
                    f.gap(10.0);
                    f.add(act_w, |ui, r| {
                        let b = r.center(act_w, btn_h);
                        ui.p.fill(b, btn_h / 2.0, c.accent);
                        ui.center(act_lbl, b, 12.0, 700, c.on_accent);
                        ui.spot(b, act_lbl, btn_h / 2.0, Act::Update).tip = Some(tr("Update now").into());
                    });
                    f.gap(6.0);
                    f.add(close_s, |ui, r| {
                        let b = r.center(close_s, close_s);
                        ui.p.circle(b.cx(), b.cy(), close_s / 2.0, c.track);
                        ui.p.icon(g::CLOSE, b, 12.0, c.dim);
                        ui.spot(b, tr("Dismiss"), close_s / 2.0, Act::UpdateDismiss).tip = Some(tr("Dismiss").into());
                    });
                    f.gap(8.0);
                }
            }
        }
        Pill::Next(start, title) => {
            let min = (start - st.now + 59) / 60;
            f.gap(16.0);
            f.icon(g::CALENDAR, 15.0, c.accent);
            f.gap(10.0);
            let w = f.sh.measure(&title, 13.0, 600, None).0.min(210.0).ceil() + 1.0;
            f.add(w, |ui, r| ui.text(&title, r, 13.0, 600, c.text));
            f.gap(8.0);
            f.text(&if min > 0 { tr("in {}").replace("{}", &format!("{min} {}", tr("min"))) } else { tr("now").to_string() }, 12.5, 400, c.dim);
            f.gap(18.0);
        }
    }
}

/// Render standalone screen-anchored notification / screenshot toast (`What::Toast`).
pub fn draw_toast(ui: &mut Ui) {
    let Some(toast) = ui.st.active_toast().cloned() else { return };
    let a = ui.p.area();
    draw_toast_card(ui, a, &toast);
}

/// Polished Smooth notification / screenshot toast card:
/// - Regular apps show their TRUE app icon in big (`46×46 DIP`).
/// - Messaging apps / contact notifications show the person or group picture in big (`46×46 DIP`)
///   with the true app icon in a small circular badge at the bottom-right corner.
/// - Click anywhere on the notification to open it; click the circular `×` countdown ring to close.
fn draw_toast_card(ui: &mut Ui, a: Rect, toast: &Toast) {
    let (st, c) = (ui.st, ui.c);
    let n = &toast.note;
    let actions = toast_has_actions(toast);
    let live_badge = lumo_core::live::classify_notification(&n.app, &n.aumid, &n.title, &n.body);
    let messaging = lumo_core::toast::is_messaging_app(&n.aumid, &n.app);
    let more = st.toast_more();

    let mut r = a.inset(16.0, if actions { 12.0 } else { 11.0 });
    let (frac, left) = toast.remaining(std::time::Instant::now());

    // Top row: BIG app icon (or BIG person/group avatar + small app icon badge on right) + text + countdown X.
    let mut top = if actions { r.cut_top(68.0) } else { r };
    let icon_slot = top.cut_left(52.0).center(50.0, 50.0);
    let badge_key = format!("toast:icon:{}", toast.seq);
    let sender_key = st.sender(n);
    let app_bmp = (!sender_key.is_empty()).then(|| st.icon(&sender_key)).flatten();

    if let Some(face) = n.face.as_ref().and_then(|f| st.icon(&format!("{}{}", crate::icons::FACE, f.path)).map(|b| (b, f.round))) {
        // Person/group picture BIG + true app icon in a crisp circular badge on the right corner!
        ui.out.sprites.push(Sprite {
            key: badge_key,
            r: icon_slot,
            draw: Drawn::ToastBadge {
                icon: Some(face.0),
                app_badge: app_bmp,
                glyph: g::PERSON,
                bg: c.card,
                fg: c.text,
                ring: c.solid,
                round: face.1 || messaging,
                is_photo: true,
            },
            magnify: false,
            delay_ms: 20,
        });
    } else if let Some(bmp) = app_bmp {
        // True app icon in BIG (including Snipping Tool's real crisp icon for screenshot toasts — NEVER a dark thumbnail!).
        ui.out.sprites.push(Sprite {
            key: badge_key,
            r: icon_slot,
            draw: Drawn::ToastBadge {
                icon: Some(bmp),
                app_badge: None,
                glyph: if toast.shot_id.is_some() { g::SNIP } else { g::BELL },
                bg: c.card,
                fg: c.text,
                ring: c.solid,
                round: false,
                is_photo: false,
            },
            magnify: false,
            delay_ms: 20,
        });
    } else if toast.shot_id.is_some() {
        // Clean Coolicons scissors badge fallback when Snipping Tool AUMID icon isn't loaded yet.
        ui.out.sprites.push(Sprite {
            key: badge_key,
            r: icon_slot,
            draw: Drawn::ToastBadge {
                icon: None,
                app_badge: None,
                glyph: g::SNIP,
                bg: c.card,
                fg: c.text,
                ring: c.solid,
                round: false,
                is_photo: false,
            },
            magnify: false,
            delay_ms: 20,
        });
    } else if let Some(picked) = lumo_core::color::Color::parse(&n.body) {
        ui.out.sprites.push(Sprite {
            key: badge_key,
            r: icon_slot.center(40.0, 40.0),
            draw: Drawn::ToastBadge {
                icon: None,
                app_badge: None,
                glyph: g::PICKER,
                bg: picked,
                fg: ink_on(picked),
                ring: c.solid,
                round: false,
                is_photo: false,
            },
            magnify: false,
            delay_ms: 20,
        });
    } else if let Some(badge) = live_badge {
        let gl = if badge.tag.contains("PARTY") || badge.tag.contains("XBOX") { g::GAME } else { g::PHONE };
        ui.out.sprites.push(Sprite {
            key: badge_key,
            r: icon_slot,
            draw: Drawn::ToastBadge {
                icon: None,
                app_badge: None,
                glyph: gl,
                bg: badge.color,
                fg: ink_on(badge.color),
                ring: c.solid,
                round: true,
                is_photo: false,
            },
            magnify: false,
            delay_ms: 20,
        });
    } else if n.app == lumo_core::APP {
        super::welcome::mark(ui, icon_slot.center(32.0, 32.0));
    } else {
        ui.out.sprites.push(Sprite {
            key: badge_key,
            r: icon_slot,
            draw: Drawn::ToastBadge {
                icon: None,
                app_badge: None,
                glyph: if messaging { g::PERSON } else { g::BELL },
                bg: c.card,
                fg: c.accent,
                ring: c.solid,
                round: messaging,
                is_photo: false,
            },
            magnify: false,
            delay_ms: 20,
        });
    }
    top.cut_left(14.0);

    // Clockwise circular countdown dismiss button (`×`).
    let close_box = top.cut_right(34.0);
    let ring_r = close_box.center(32.0, 32.0);
    let ring_col = live_badge.map_or(c.text.alpha(0.92), |b| b.color);
    let cd_id = toast.seq.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (toast.duration.as_millis() as u64);
    ui.out.countdown = Some((cd_id, ring_r, frac, left, toast.is_paused(), ring_col, c.track));
    ui.p.icon(g::CLOSE, ring_r, 12.0, c.dim);
    let ds = ui.spot(ring_r, tr("Dismiss"), 16.0, Act::NoteDismiss(n.id));
    ds.alt = if n.aumid.is_empty() { Act::None } else { Act::MuteNotify(n.aumid.clone()) };
    top.cut_right(8.0);

    // Whole notification body opens the notification directly on click.
    let open_act = if let Some(shot_id) = toast.shot_id {
        Act::OpenShot(shot_id)
    } else {
        match &toast.to {
            To::Sender => Act::NoteOpen(n.id),
            To::Thread(id) => Act::Agent(id.clone()),
            To::Update => Act::Open(What::Update),
        }
    };
    let content_spot = ui.spot(top, &format!("{}: {}", n.app, n.title), 10.0, open_act);
    content_spot.glow = None;
    if let Some(shot_id) = toast.shot_id {
        content_spot.take = Some(shot_id);
    }

    let body_line = n.body.replace('\n', " ");
    let app = if n.app.is_empty() { lumo_core::APP } else { &n.app };
    let meta = if more > 0 { format!("{app} · {}", tr("{} more").replace("{}", &more.to_string())) } else { app.to_string() };

    let mut meta_r = rect(top.x, top.y, top.w, 16.0);
    if let Some(badge) = live_badge {
        let tw = ui.p.measure(badge.tag, 9.5, 700) + 12.0;
        let tag_r = meta_r.cut_left(tw).center(tw, 15.0);
        ui.p.fill(tag_r, 7.5, badge.color);
        ui.center(badge.tag, tag_r, 9.5, 700, ink_on(badge.color));
        meta_r.cut_left(6.0);
    }
    ui.text(&meta, meta_r, 11.5, 600, c.dim);
    if more > 0 {
        let mw = ui.p.measure(&meta, 11.5, 600).min(meta_r.w);
        ui.spot(rect(meta_r.x, meta_r.y, mw, meta_r.h), tr("Next notification"), 6.0, Act::ToastNext);
    }

    let sender_title = if n.title.is_empty() { app } else { &n.title };
    ui.text(sender_title, rect(top.x, top.y + 16.0, top.w, 20.0), 15.0, 700, c.text);
    if !body_line.is_empty() {
        ui.p.text(
            &body_line,
            rect(top.x, top.y + 36.0, top.w, 33.0),
            TextStyle { size: 12.2, weight: 500, align: Align::Left, color: c.dim, wrap: true },
        );
    }
}

fn fit_toast_line(ui: &Ui, text: &str, max_w: f32, size: f32, weight: u16) -> String {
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

/// `482913` → `482 913`.
pub fn spaced(d: &str) -> String {
    let n = d.chars().count();
    if n < 5 || d.contains(['-', ' ']) {
        return d.into();
    }
    d.chars().take(n / 2).chain([' ']).chain(d.chars().skip(n / 2)).collect()
}

/// Shared Smooth OTP digit-card layout used by both the expanded pill and standalone `What::Code`.
fn draw_code_card(ui: &mut Ui, a: Rect, k: &Code) {
    let c = ui.c;
    let mut r = a.inset(16.0, 14.0);
    let digits_row = r.cut_top(58.0);
    let chars: Vec<char> = k.digits.chars().collect();
    let n = chars.len().max(1);
    let half = if n >= 5 { n / 2 } else { n };
    let gap = 7.0;
    let mid = 12.0;
    let tile_w = ((digits_row.w - (n.saturating_sub(1) as f32 * gap) - if half < n { mid - gap } else { 0.0 }) / n as f32).clamp(32.0, 48.0);
    let total_w = n as f32 * tile_w + (n.saturating_sub(1) as f32 * gap) + if half < n { mid - gap } else { 0.0 };
    let mut x = digits_row.cx() - total_w / 2.0;
    let bg = if k.copied { c.good } else { c.card.mix(c.track, 0.35) };
    let fg = if k.copied { ink_on(c.good) } else { c.text };
    for (i, ch) in chars.into_iter().enumerate() {
        let tile = rect(x, digits_row.y, tile_w, digits_row.h);
        let tile_rad = (tile_w * 0.44).min(20.0);
        if k.copied {
            ui.p.fill(tile.inset(-1.5, -1.5), tile_rad + 1.5, c.good.alpha(0.26));
        } else {
            ui.p.stroke(tile.inset(-0.5, -0.5), tile_rad + 0.5, 1.0, c.line);
        }
        ui.out.sprites.push(Sprite {
            key: format!("otp:{i}"),
            r: tile,
            draw: Drawn::PillDigit { ch, bg, fg, radius: tile_rad },
            magnify: false,
            delay_ms: i as u32 * if k.copied { 36 } else { 28 },
        });
        x += tile_w + if i + 1 == half { mid } else { gap };
    }
    r.cut_top(14.0);
    let mut foot = r.cut_top(34.0);
    let btn_label = if k.copied { tr("Copied") } else { tr("Copy") };
    let btn_w = (ui.p.measure(btn_label, 13.0, 700) + 46.0).max(90.0);
    let btn = foot.cut_right(btn_w);
    ui.p.fill(btn, btn.h / 2.0, c.good);
    let ink = ink_on(c.good);
    let tw = ui.p.measure(btn_label, 13.0, 700) + 20.0;
    let mut row = btn.center(tw.min(btn.w - 12.0), btn.h);
    ui.p.icon(if k.copied { g::CHECK } else { g::COPY }, row.cut_left(15.0), 13.5, ink);
    row.cut_left(5.0);
    ui.text(btn_label, row, 13.0, 700, ink);
    ui.spot(btn, btn_label, btn.h / 2.0, Act::CopyCode);
    foot.cut_right(8.0);
    ui.p.icon(g::KEY, foot.cut_left(18.0), 14.5, if k.copied { c.good } else { c.accent });
    foot.cut_left(6.0);
    let from_fit = fit_toast_line(ui, &k.from, foot.w, 13.0, 600);
    ui.text(&from_fit, foot, 13.0, 600, c.text);
}

/// A one-time code from a notification.
pub fn code(ui: &mut Ui) {
    let Some(k) = ui.st.code.clone() else { return };
    let area = ui.p.area();
    draw_code_card(ui, area, &k);
}

#[cfg(test)]
mod tests {
    #[test]
    fn show_desktop_is_a_button_without_a_panel() {
        use super::*;
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let st = State::new(Default::default(), look);
        assert!(matches!(whole(&st, Island::ShowDesktop), Some((_, Act::ShowDesktop))));
    }

    #[test]
    fn codes_are_split_in_half() {
        assert_eq!(super::spaced("482913"), "482 913");
        assert_eq!(super::spaced("1234"), "1234");
        assert_eq!(super::spaced("AB-12-CD"), "AB-12-CD");
    }

    #[test]
    fn pill_height_expands_for_notifications_and_codes_then_collapses() {
        use super::*;
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.cfg.alerts.anchor = lumo_core::config::NotifyAnchor::InPill;
        let rest_h = height(&st);
        assert_eq!(pill_height(&st), rest_h);
        let soon = std::time::Instant::now() + std::time::Duration::from_secs(30);
        st.code = Some(Code { digits: "482913".into(), from: "Bank".into(), copied: false, copied_at: None, compact: false, until: soon });
        assert_eq!(pill_height(&st), 134.0);
        st.code.as_mut().unwrap().compact = true;
        assert_eq!(pill_height(&st), rest_h);
        st.code = None;
        let note = lumo_platform::notify::Note { id: 1, app: "WhatsApp".into(), aumid: "WA".into(), title: "Maya".into(), body: "Lunch?".into(), at: 1, face: None, link: None };
        st.toast = Some(Toast::new(note.clone(), std::time::Duration::from_secs(6), To::Sender));
        // Notifications and screenshot toasts share the clean buttonless 88 DIP card.
        assert_eq!(pill_height(&st), 88.0);
        // Screenshot toast NEVER hijacks Pill 2; it renders as a clean standalone toast (88 DIP).
        st.toast = Some(Toast::shot(99, note, std::time::Duration::from_secs(6)));
        assert_eq!(pill_height(&st), rest_h);
        assert_eq!(toast_size(&st), (376.0, 88.0));
        assert!(st.standalone_toast().is_some());
    }

    #[test]
    fn status_island_highlights_only_tray_chevron_not_quick_zone() {
        use super::*;
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.battery = Some(lumo_platform::power::Battery { percent: 60, plugged: false, charging: false, saver: false, minutes: Some(180) });
        let ctx = Ctx { apps: 6, monitor: 0, w: 1920.0, h: 1080.0 };
        let gfx = lumo_compose::Gfx::new().unwrap();
        let (w, h) = size(&st, &gfx.shared, ctx, Island::Status);
        gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, w, h), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Island::Status);
                let chevron = ui.out.spots.iter().find(|s| matches!(s.act, Act::Toggle(What::Background))).expect("chevron spot");
                assert!(chevron.glow.is_some(), "^ button must highlight cleanly as a circle");
                let qs = ui.out.spots.iter().find(|s| matches!(s.act, Act::Toggle(What::Quick(Quick::Main)))).expect("quick settings spot");
                assert!(qs.glow.is_none(), "Wi-Fi/Volume/Battery zone must not draw a split hover highlight box");
            })
        })
        .unwrap();
    }

    #[test]
    fn notifications_omit_open_close_buttons_and_render_true_app_icon_or_messaging_badge() {
        use super::*;
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let gfx = lumo_compose::Gfx::new().unwrap();
        let mut st = State::new(Default::default(), look);
        let ctx = Ctx { apps: 6, monitor: 0, w: 1920.0, h: 1080.0 };

        // 1. Standard non-messaging app: BIG true app icon, no Open/Dismiss buttons.
        let app_bmp = lumo_compose::Bitmap::new(4, 4, vec![255; 64]);
        st.icons.borrow_mut().insert("MSEdge".into(), Some(app_bmp.clone()));
        let n1 = lumo_platform::notify::Note { id: 10, app: "Edge".into(), aumid: "MSEdge".into(), title: "Download".into(), body: "Ready".into(), at: 100, face: None, link: None };
        let t1 = Toast::new(n1.clone(), std::time::Duration::from_secs(6), To::Sender);
        let t1_key = crate::views::key(&st, &What::Toast);
        st.toast = Some(t1);
        let k1 = crate::views::key(&st, &What::Toast);
        assert_ne!(t1_key, k1);
        let (w, h) = toast_size(&st);
        gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, w, h), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw_toast(&mut ui);
                // Only two spots: clickable notification body (`NoteOpen`) + circular `×` (`NoteDismiss`).
                assert_eq!(ui.out.spots.iter().filter(|s| matches!(s.act, Act::NoteOpen(10))).count(), 1);
                assert_eq!(ui.out.spots.iter().filter(|s| matches!(s.act, Act::NoteDismiss(10))).count(), 1);
                assert!(!ui.out.spots.iter().any(|s| s.label == "Open"), "Open button must be removed");
                let badge = ui.out.sprites.iter().find(|s| s.key.starts_with("toast:icon:")).expect("badge sprite");
                match &badge.draw {
                    Drawn::ToastBadge { icon: Some(_), app_badge: None, is_photo: false, .. } => {}
                    _ => panic!("expected big true app icon without photo badge"),
                }
            })
        })
        .unwrap();

        // 2. Messaging app with contact avatar: BIG circular avatar + small circular true app icon badge!
        let face_bmp = lumo_compose::Bitmap::new(4, 4, vec![200; 64]);
        let wa_bmp = lumo_compose::Bitmap::new(4, 4, vec![120; 64]);
        st.icons.borrow_mut().insert(format!("{}maya.png", crate::icons::FACE), Some(face_bmp));
        st.icons.borrow_mut().insert("WhatsApp".into(), Some(wa_bmp));
        let n2 = lumo_platform::notify::Note {
            id: 10,
            app: "WhatsApp".into(),
            aumid: "WhatsApp".into(),
            title: "Maya".into(),
            body: "Second message same second!".into(),
            at: 100,
            face: Some(lumo_core::toast::Face { path: "maya.png".into(), round: true }),
            link: None,
        };
        st.toast = Some(Toast::new(n2, std::time::Duration::from_secs(6), To::Sender));
        let k2 = crate::views::key(&st, &What::Toast);
        // Even with identical id=10 and timestamp at=100, distinct `Toast.seq` guarantees Page bounce swap!
        assert_eq!(crate::views::change(&k1, &k2), crate::views::Change::Page, "same-id/same-second notification must trigger Page bounce swap");
        gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, w, h), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw_toast(&mut ui);
                let badge = ui.out.sprites.iter().find(|s| s.key.starts_with("toast:icon:")).expect("avatar badge");
                match &badge.draw {
                    Drawn::ToastBadge { icon: Some(_), app_badge: Some(_), is_photo: true, round: true, .. } => {}
                    _ => panic!("expected big circular messaging avatar + small circular true app icon badge"),
                }
            })
        })
        .unwrap();
    }

    #[test]
    fn extreme_bar_heights_and_customization_stay_in_bounds() {
        use super::*;
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let gfx = lumo_compose::Gfx::new().unwrap();
        for (bh, icon_sz, gap, show_all) in [(34.0, 30.0, 2.0, false), (44.0, 26.0, 8.0, true), (54.0, 32.0, 16.0, true)] {
            let mut cfg = lumo_core::config::Config::default();
            cfg.bar.height = bh;
            cfg.bar.icon_size = icon_sz;
            cfg.bar.gap = gap;
            cfg.bar.show_search = show_all;
            cfg.bar.show_switcher = show_all;
            cfg.bar.show_clips = show_all;
            cfg.bar.toggle_tray_pin("tray:test");
            let mut st = State::new(cfg, look);
            st.tasks.push(lumo_core::tasks::Task { id: "app:a".into(), windows: vec![1], pinned: true });
            st.active = 1;
            let mut ti = lumo_platform::tray::Icon::default();
            ti.pin_key = "tray:test".into();
            ti.image = Some(lumo_platform::image::Pixels { w: 1, h: 1, bgra: vec![255; 4] }.into());
            st.tray.push(ti);
            st.agents = Some(vec![lumo_core::agents::Agent { id: "a".into(), title: "Fix".into(), project: "Smooth".into(), run: String::new(), phase: Phase::Working }]);
            st.cfg.alerts.agents = lumo_core::config::Agents::All;
            st.live_call = Some(LiveCall {
                info: lumo_core::live::CallInfo {
                    key: "demo:xbox".into(),
                    app: "Xbox Party Chat Host".into(),
                    detail: "In party".into(),
                    kind: lumo_core::live::CallKind::Party,
                    color: rgb(0x22c55e),
                    camera: false,
                },
                activity: lumo_platform::privacy::Activity {
                    key: "demo:xbox".into(),
                    icon_key: "demo:xbox".into(),
                    pid: 0,
                    exe: String::new(),
                    aumid: String::new(),
                    name: "Xbox Party Chat Host".into(),
                    kind: lumo_platform::privacy::ActivityKind::Party,
                    camera: false,
                    screen: false,
                },
                started: std::time::Instant::now(),
                dismissed: false,
                demo_until: None,
            });
            let ctx = Ctx { apps: 6, monitor: 0, w: 1920.0, h: 1080.0 };
            for i in [Island::Apps, Island::Pill, Island::Activity, Island::Clock, Island::Status, Island::Tray, Island::Cpu] {
                let (w, h) = size(&st, &gfx.shared, ctx, i);
                assert_eq!(h, bh, "{i:?} height at {bh}");
                assert!(w > 0.0, "{i:?} width at {bh}");
                gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
                    p.inner(rect(0.0, 0.0, w, h), |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        draw(&mut ui, i);
                        for sp in &ui.out.sprites {
                            assert!(sp.r.y >= -0.5 && sp.r.bottom() <= h + 0.5, "{i:?} sprite {:?} overflows {h}", sp.r);
                        }
                        for spot in &ui.out.spots {
                            assert!(spot.r.y >= -0.5 && spot.r.bottom() <= h + 0.5, "{i:?} spot {:?} overflows {h}", spot.r);
                        }
                    })
                })
                .unwrap();
            }
        }
    }

    #[test]
    fn overflow_partition_counts_groups_and_apps_consistently() {
        use super::{app_bar_slot_count, partition_app_entries, AppBarEntry};
        let mut st = crate::state::State::new(
            lumo_core::config::Config::default(),
            lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None },
        );
        st.cfg.bar.pins = Some(vec!["a".into(), "b".into(), "c".into(), "d".into()]);
        st.cfg.bar.bar_groups.push(lumo_core::config::BarGroup {
            id: "g1".into(),
            name: "Work".into(),
            apps: vec!["a".into(), "b".into()],
        });
        st.tasks = vec!["a", "b", "c", "d"]
            .into_iter()
            .map(|id| lumo_core::tasks::Task { id: id.into(), windows: vec![], pinned: true })
            .collect();
        // Collapsed group ("a"+"b") = 1 slot + "c" = 1 + "d" = 1 => 3 total slots.
        assert_eq!(app_bar_slot_count(&st, 0), 3);
        let (vis, ov) = partition_app_entries(&st, 0, 3);
        assert_eq!(vis.len(), 3);
        assert!(ov.is_empty());
        let (vis2, ov2) = partition_app_entries(&st, 0, 2);
        assert_eq!(vis2.len(), 2);
        assert_eq!(ov2.len(), 1);
        assert!(matches!(&ov2[0], AppBarEntry::App(t) if t.id == "d"));
    }
}
