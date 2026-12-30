//! The pill's main panel: calm, sculpted Smooth Bento dashboard, flagship Music/Video/Lyrics player, and Tools.
use super::bar::{music_color, percent, volume_glyph};
use crate::state::*;
use crate::ui::*;
use lumo_compose::Align;
use lumo_core::color::{rgb, Color};
use lumo_core::config::{Island, PillIdle};
use lumo_core::date::{clock, countdown, minutes};
use lumo_core::i18n::{capital, long_date, tr, weekday_short};
use lumo_core::stash::StashKind;
use lumo_core::{rect, Rect};

const W: f32 = 474.0;
const PAD: f32 = 18.0;
const DRAWER_LIST: f32 = 248.0;

fn weeks(st: &State) -> usize {
    if !st.month {
        return 1;
    }
    let first = lumo_core::date::Date::new(st.day.y, st.day.m, 1);
    let start = first.week_start(st.cfg.general.week_starts_monday);
    ((first.days() - start.days()) as usize + first.month_len() as usize).div_ceil(7)
}
fn agenda_height(st: &State) -> f32 {
    let n = st.agenda(st.day).len();
    if n == 0 {
        38.0
    } else {
        n.min(4) as f32 * 38.0
    }
}
fn compact_clock(st: &State) -> String {
    let min = minutes(st.now);
    let h = (min / 60).rem_euclid(24);
    let m = min.rem_euclid(60);
    if st.h24() {
        format!("{h}:{m:02}")
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        format!("{h12}:{m:02}")
    }
}

fn bar_shows_weather(st: &State) -> bool {
    st.cfg.bar.order.contains(&Island::Pill) && matches!(st.cfg.bar.idle, PillIdle::Weather | PillIdle::DateWeather)
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let h = &st.cfg.home;
    let mut y = PAD + 46.0 + 14.0;
    if st.active_live().is_some() {
        y += 62.0 + 12.0;
    }
    if h.media && st.track.is_some() {
        y += 108.0 + 12.0;
    }
    if st.home_drawer.is_some() {
        y += 34.0 + 8.0 + DRAWER_LIST + 12.0;
    } else {
        if h.timer || h.todo {
            y += 206.0 + 12.0;
        }
        // Calm, unclipped Memory & Free thick-ring telemetry cards.
        y += 74.0 + 12.0;
    }
    if h.calendar {
        if st.month {
            y += 32.0 + 22.0 + weeks(st) as f32 * 38.0 + 8.0 + agenda_height(st) + 8.0 + 38.0 + PAD;
        } else {
            let show_sel_agenda = st.selected_day != st.today() && !st.agenda(st.selected_day).is_empty();
            let day_agenda = if show_sel_agenda { 42.0 } else { 0.0 };
            y += 62.0 + day_agenda + PAD;
        }
    } else {
        y += PAD - 6.0;
    }
    (W, y.min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let h = &st.cfg.home;
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.out.entrance = Some(Entrance::card(0));
    *st.home_timer_rect.borrow_mut() = None;
    *st.home_todo_rect.borrow_mut() = None;

    // Calm, poised single-row header:
    // Bold tabular clock (`16:29`, no bulky AM/PM) + stacked greeting / date
    // + 5 strictly identical 34×34 DIP circular buttons (`Tools`, `File Shelf`, `Clipboard`, `Mail`, `Notifications` + badge).
    let mut top_row = a.cut_top(46.0);
    a.cut_top(14.0);

    let btn_size = 34.0;
    let btn_r = match c.pack {
        lumo_core::color::Pack::Graphite | lumo_core::color::Pack::Ink => c.control_radius,
        _ => btn_size / 2.0,
    };
    let icon_sz = 16.5;

    let bell_r = top_row.cut_right(btn_size).center(btn_size, btn_size);
    let notes_open = st.home_drawer == Some(Tab::Notes);
    ui.p.fill(bell_r, btn_r, if notes_open { c.accent } else { c.card });
    ui.p.icon(g::BELL, bell_r, icon_sz, if notes_open { c.on_accent } else { c.text });
    let unread = st.unread();
    if unread > 0 && !notes_open {
        let badge = if unread > 99 { "99+".to_string() } else { unread.to_string() };
        let bw = (ui.p.measure(&badge, 10.0, 700) + 8.0).max(17.0);
        let br = rect(bell_r.right() - bw * 0.65, bell_r.y - 3.0, bw, 17.0);
        ui.p.fill(br, 8.5, c.accent);
        ui.center(&badge, br, 10.0, 700, c.on_accent);
    }
    ui.spot(bell_r, tr("Notifications"), btn_r, Act::HomeDrawer(Some(Tab::Notes))).tip = Some(tr("Notifications").into());
    top_row.cut_right(5.0);

    let mail_r = top_row.cut_right(btn_size).center(btn_size, btn_size);
    ui.p.fill(mail_r, btn_r, c.card);
    ui.p.icon(g::MAIL, mail_r, icon_sz, c.text);
    if st.mail.unread_count() > 0 {
        ui.p.circle(mail_r.right() - 4.5, mail_r.y + 4.5, 3.6, c.accent);
    }
    ui.spot(mail_r, tr("Mail"), btn_r, Act::Open(What::Mail)).tip = Some(tr("Mail").into());
    top_row.cut_right(5.0);

    let clips_r = top_row.cut_right(btn_size).center(btn_size, btn_size);
    ui.p.fill(clips_r, btn_r, c.card);
    ui.p.icon(g::CLIPBOARD, clips_r, icon_sz, c.text);
    ui.spot(clips_r, tr("Clipboard"), btn_r, Act::Open(What::Clips)).tip = Some(tr("Clipboard").into());
    top_row.cut_right(5.0);

    let shelf_r = top_row.cut_right(btn_size).center(btn_size, btn_size);
    ui.p.fill(shelf_r, btn_r, c.card);
    ui.p.icon(g::SHELF, shelf_r, icon_sz, if st.shelf.is_empty() { c.text } else { c.accent });
    let shelf_n = st.shelf.len();
    if shelf_n > 0 {
        let badge = if shelf_n > 99 { "99+".to_string() } else { shelf_n.to_string() };
        let bw = (ui.p.measure(&badge, 10.0, 700) + 8.0).max(17.0);
        let br = rect(shelf_r.right() - bw * 0.65, shelf_r.y - 3.0, bw, 17.0);
        ui.p.fill(br, 8.5, c.accent);
        ui.center(&badge, br, 10.0, 700, c.on_accent);
    }
    ui.spot(shelf_r, tr("File Shelf"), btn_r, Act::OpenShelf).tip = Some(tr("File Shelf").into());
    top_row.cut_right(5.0);

    let tools_r = top_row.cut_right(btn_size).center(btn_size, btn_size);
    ui.p.fill(tools_r, btn_r, c.card);
    ui.p.icon(g::TOOLS, tools_r, icon_sz, c.text);
    ui.spot(tools_r, tr("Tools"), btn_r, Act::Open(What::Tools)).tip = Some(tr("Tools").into());
    top_row.cut_right(8.0);

    let time = compact_clock(st);
    let clock_weight = if c.pack == lumo_core::color::Pack::Ink { 400 } else { 800 };
    let clock_size = if c.pack == lumo_core::color::Pack::Poster { 25.0 } else { 30.0 };
    let tw = (ui.p.measure(&time, clock_size, clock_weight).ceil() + if c.pack == lumo_core::color::Pack::Poster { 18.0 } else { 4.0 }).min(top_row.w * 0.44);
    let clock_box = top_row.cut_left(tw);
    if c.pack == lumo_core::color::Pack::Poster {
        ui.p.fill(clock_box.center(clock_box.w, 36.0), c.control_radius, c.accent);
        ui.enter_heading("home:hdr:clock", &time, clock_box, clock_size, 700, c.on_accent, Align::Center);
    } else {
        ui.enter_heading("home:hdr:clock", &time, clock_box, clock_size, clock_weight, c.text, Align::Left);
    }
    top_row.cut_left(12.0);

    // Clean 2-line greeting + date stack (bounces smoothly on Home open via `enter_text_line`).
    let hour = (minutes(st.now) / 60).rem_euclid(24);
    let greet = tr(lumo_core::date::greeting_key(hour));
    let today = st.today();
    let long_s = capital(&long_date(today));
    let short_s = format!("{} {} {}", weekday_short(today.weekday()).trim_end_matches('.'), lumo_core::i18n::month_short(today.m), today.d);
    let base_date = if ui.p.measure(&long_s, 11.8, 500) <= top_row.w - 2.0 { long_s } else { short_s };
    let wx_temp = (!bar_shows_weather(st)).then(|| {
        st.current_weather
            .as_ref()
            .map(|cw| super::bar::degrees(st, cw.temp_c))
            .or_else(|| st.weather.as_ref().map(|w| super::bar::degrees(st, w.temp)))
    }).flatten();
    let date_line = match &wx_temp {
        Some(deg) => {
            let candidate = format!("{base_date} · {deg}");
            if ui.p.measure(&candidate, 11.8, 500) <= top_row.w - 2.0 {
                candidate
            } else {
                base_date
            }
        }
        None => base_date,
    };
    ui.enter_text_line("home:hdr:greet", greet, rect(top_row.x, top_row.y + 4.0, top_row.w, 20.0), 13.8, 700, c.text, Align::Left, 1);
    let sub_r = rect(top_row.x, top_row.y + 24.0, top_row.w, 18.0);
    ui.enter_text_line("home:hdr:date", &date_line, sub_r, 11.8, 500, c.dim, Align::Left, 2);
    if wx_temp.is_some() {
        ui.spot(sub_r, tr("Weather"), 8.0, Act::Open(What::Weather)).glow = None;
    }

    if let Some(live) = st.active_live().cloned() {
        live_call_strip(ui, a.cut_top(62.0), &live);
        a.cut_top(12.0);
    }

    if h.media && st.track.is_some() {
        media_card(ui, a.cut_top(108.0));
        a.cut_top(12.0);
    }

    if let Some(drawer) = st.home_drawer {
        let mut bar = a.cut_top(34.0);
        a.cut_top(8.0);
        let back = bar.cut_left(30.0).center(28.0, 28.0);
        ui.icon_button(back, g::BACK, tr("Back"), Act::HomeDrawer(None));
        bar.cut_left(8.0);
        let label = match drawer {
            Tab::Notes => tr("Notifications"),
            Tab::Stash => tr("Stash"),
            Tab::Todo => tr("To do"),
        };
        ui.text(label, bar, 15.0, 700, c.text);
        let list = a.cut_top(DRAWER_LIST);
        a.cut_top(12.0);
        let rows = rows(st, drawer);
        if rows == 0 {
            match drawer {
                Tab::Stash => ui.empty(list, g::STASH, tr("Nothing here yet"), tr("What you copy waits here for you")),
                Tab::Notes if st.notes_denied => {
                    ui.empty(rect(list.x, list.y, list.w, list.h - 40.0), g::BELL, tr("Windows is not sharing notifications"), tr("Allow access in Windows settings"));
                    let b = rect(list.cx() - 80.0, list.bottom() - 40.0, 160.0, 32.0);
                    ui.button(b, None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-notifications".into()));
                }
                Tab::Notes => ui.empty(list, g::BELL, tr("No notifications"), tr("Enjoy the quiet")),
                Tab::Todo => ui.empty(list, g::TODO, tr("All done"), tr("Write down what you must not forget")),
            }
        } else {
            ui.out.body = Some((list, rows as f32 * row_height(drawer) + 36.0));
        }
    } else {
        if h.timer || h.todo {
            let row = a.cut_top(206.0);
            a.cut_top(12.0);
            let share = st.home_timer_share();
            let timer_open = st.timer_presets_open || st.timer_expanded || st.home_focus == HomeFocus::Timer || share > 0.53;
            let timer_expand = ((share - 0.50) / 0.11).clamp(0.0, 1.0);
            let todo_expand = ((0.50 - share) / 0.11).clamp(0.0, 1.0);
            match (h.timer, h.todo) {
                (true, true) => {
                    let gap = 12.0;
                    let avail = row.w - gap;
                    let timer_w = (avail * share).round();
                    let t_rect = rect(row.x, row.y, timer_w, row.h);
                    let todo_rect = rect(row.x + timer_w + gap, row.y, avail - timer_w, row.h);
                    *st.home_timer_rect.borrow_mut() = Some(t_rect);
                    *st.home_todo_rect.borrow_mut() = Some(todo_rect);
                    timer_card(ui, t_rect, timer_open, timer_expand);
                    todo_card(ui, todo_rect, share > 0.54, todo_expand);
                }
                (true, false) => {
                    *st.home_timer_rect.borrow_mut() = Some(row);
                    timer_card(ui, row, timer_open, if timer_open { 1.0 } else { 0.0 });
                }
                (false, true) => {
                    *st.home_todo_rect.borrow_mut() = Some(row);
                    todo_card(ui, row, false, todo_expand);
                }
                _ => {}
            }
        }
        telemetry_row(ui, a.cut_top(74.0));
        a.cut_top(12.0);
    }

    if h.calendar {
        if st.month {
            calendar_expanded(ui, a);
        } else {
            week_strip(ui, a.cut_top(62.0));
            let day_events = st.agenda(st.selected_day);
            if st.selected_day != st.today() && !day_events.is_empty() && a.h >= 38.0 {
                a.cut_top(8.0);
                let (start, end, title, _, _) = &day_events[0];
                let bar = a.cut_top(34.0);
                ui.p.fill(bar, 11.0, c.card);
                ui.p.fill(rect(bar.x + 8.0, bar.y + 8.0, 3.0, bar.h - 16.0), 1.5, c.accent);
                let mut inner = bar.inset(18.0, 0.0);
                let all_day = end - start >= 86400;
                let when = if all_day { tr("All day").to_string() } else { clock(minutes(*start), st.h24()) };
                let ww = ui.p.measure(&when, 11.5, 600) + 10.0;
                ui.text(&when, inner.cut_left(ww), 11.5, 600, c.dim);
                if day_events.len() > 1 {
                    let extra = format!("+{}", day_events.len() - 1);
                    let ew = ui.p.measure(&extra, 11.5, 700) + 8.0;
                    ui.right(&extra, inner.cut_right(ew), 11.5, 700, c.accent);
                }
                ui.text(title, inner, 12.5, 600, c.text);
                ui.spot(bar, title, 11.0, Act::Month);
            }
        }
    }
}

fn live_call_strip(ui: &mut Ui, r: Rect, call: &LiveCall) {
    let (st, c) = (ui.st, ui.c);
    let rec = call.is_recording() && st.active_call().is_none();
    let muted = st.sound.mic_muted;
    let deaf = st.sound.call_muted;
    let live_col = if rec || muted { c.bad } else { call.info.color };
    // Smooth opaque-to-opaque emerald-to-card horizontal gradient (zero gamma banding seam!).
    ui.p.fill_gradient(
        r,
        c.card_radius,
        &[(0.0, c.card.mix(live_col, 0.28)), (0.55, c.card.mix(live_col, 0.10)), (1.0, c.card)],
        true,
    );
    let mut a = r.inset(12.0, 9.0);
    let av = a.cut_left(36.0).center(36.0, 36.0);
    let bmp = (!call.activity.icon_key.starts_with("demo:"))
        .then(|| st.icon(&call.activity.icon_key).or_else(|| st.icon(&call.info.key)))
        .flatten();
    if let Some(b) = bmp {
        ui.p.image_fit(&b, av, 1.0);
    } else {
        ui.p.circle(av.cx(), av.cy(), 18.0, live_col);
        let gl = if rec {
            g::RECORD
        } else if call.info.kind == lumo_core::live::CallKind::Party {
            g::GAME
        } else {
            g::PHONE
        };
        ui.p.icon(gl, av, 18.0, ink_on(live_col));
    }
    a.cut_left(10.0);

    // Full-card spot FIRST (zero cutout!), then nested control circles SECOND (`.rposition` wins).
    ui.spot(r, &call.info.app, c.card_radius, Act::Open(What::Call));

    let _btns_start = if rec {
        let stop_r = a.cut_right(34.0).center(32.0, 32.0);
        ui.p.circle(stop_r.cx(), stop_r.cy(), 16.0, c.bad);
        ui.p.icon(g::STOP, stop_r, 12.5, Color::WHITE);
        ui.spot(stop_r, tr("Stop recording"), 16.0, Act::StopRecording);
        stop_r.x
    } else {
        let open_r = a.cut_right(32.0).center(30.0, 30.0);
        ui.p.circle(open_r.cx(), open_r.cy(), 15.0, c.card);
        ui.p.icon(g::EXTERNAL, open_r, 13.5, c.text);
        ui.spot(open_r, tr("Open"), 15.0, Act::CallOpenApp).tip = Some(tr("Open").into());
        a.cut_right(6.0);

        let deaf_r = a.cut_right(32.0).center(30.0, 30.0);
        ui.p.circle(deaf_r.cx(), deaf_r.cy(), 15.0, if deaf { c.bad } else { c.card });
        ui.p.icon(if deaf { g::MUTE } else { g::HEADPHONES }, deaf_r, 14.0, if deaf { Color::WHITE } else { c.text });
        ui.spot(deaf_r, tr("Sound"), 15.0, Act::ToggleCallMute).role = Role::Toggle(deaf);
        a.cut_right(6.0);

        let mic_r = a.cut_right(32.0).center(30.0, 30.0);
        ui.p.circle(mic_r.cx(), mic_r.cy(), 15.0, if muted { c.bad } else { c.card });
        ui.p.icon(if muted { g::MIC_OFF } else { g::MIC }, mic_r, 14.0, if muted { Color::WHITE } else { c.text });
        ui.spot(mic_r, if muted { tr("Unmute") } else { tr("Mute") }, 15.0, Act::ToggleMicMute).role = Role::Toggle(muted);
        mic_r.x
    };
    a.cut_right(8.0);
    let elapsed = countdown(call.elapsed_secs(std::time::Instant::now()));
    ui.text(&call.info.app, rect(a.x, a.y + 3.0, a.w, 19.0), 13.5, 700, c.text);
    let ew = ui.p.measure(&elapsed, 12.0, 700) + 6.0;
    ui.text(&elapsed, rect(a.x, a.y + 23.0, ew, 17.0), 12.0, 700, live_col);
    ui.text(&format!("· {}", call.info.detail), rect(a.x + ew, a.y + 23.0, (a.w - ew).max(0.0), 17.0), 12.0, 500, c.dim);
}

fn media_card(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let Some(t) = &st.track else { return };
    let tint = music_color(st);
    let rad = c.card_radius;
    if c.pack == lumo_core::color::Pack::Ink {
        ui.card(r);
    } else {
        ui.p.fill_gradient(
            r,
            rad,
            &[(0.0, c.card.mix(tint, 0.28)), (0.60, c.card.mix(tint, 0.11)), (1.0, c.card)],
            true,
        );
    }
    let mut a = r.inset(12.0, 10.0);
    let mut top = a.cut_top(52.0);
    let cover = top.cut_left(52.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, cover, (rad - 4.0).clamp(8.0, 14.0), 1.0),
        None => {
            ui.p.fill(cover, (rad - 4.0).clamp(8.0, 14.0), c.track);
            ui.picture(&IconRef::App(t.app.clone()), cover.center(30.0, 30.0));
        }
    }
    ui.spot(cover, tr("Music"), (rad - 4.0).clamp(8.0, 14.0), Act::Open(What::Music)).detail = t.title.clone();
    top.cut_left(11.0);

    // Inline transport keys on right (big solid Play/Pause + Prev/Next).
    let keys = top.cut_right(112.0);
    use lumo_platform::media::Cmd;
    let m = keys.center(110.0, 36.0);
    let [p, k, n] = [0.0, 37.0, 78.0].map(|x| rect(m.x + x, m.y, if x == 37.0 { 36.0 } else { 30.0 }, 36.0));
    if t.can_prev {
        ui.icon_button(p.center(28.0, 28.0), g::PREV, tr("Previous"), Act::Media(Cmd::Prev));
    }
    let play_c = k.center(36.0, 36.0);
    let play_bg = match c.pack {
        lumo_core::color::Pack::Poster | lumo_core::color::Pack::Graphite | lumo_core::color::Pack::Glow => c.accent,
        _ => c.text,
    };
    ui.p.circle(play_c.cx(), play_c.cy(), 18.0, play_bg);
    ui.p.icon(if t.playing { g::PAUSE } else { g::PLAY }, play_c, 14.5, ink_on(play_bg));
    ui.spot(play_c, if t.playing { tr("Pause") } else { tr("Play") }, 18.0, Act::Media(Cmd::Toggle));
    if t.can_next {
        ui.icon_button(n.center(28.0, 28.0), g::NEXT, tr("Next"), Act::Media(Cmd::Next));
    }
    top.cut_right(6.0);

    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    ui.text(&t.title, rect(top.x, top.y + 7.0, top.w, 20.0), 14.0, 600, c.text);
    ui.text(artist, rect(top.x, top.y + 26.0, top.w, 17.0), 12.0, 400, c.dim);
    // Clicking the title area expands to the full-bleed Music player.
    ui.spot(top, tr("Music"), 10.0, Act::Open(What::Music)).detail = t.title.clone();

    a.cut_top(6.0);
    let now = t.now();
    let v = if t.duration > 0.0 { (now / t.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let line = a.cut_top(16.0);
    if c.pack == lumo_core::color::Pack::Graphite {
        let segs = 28usize;
        let lit = (v * segs as f32).round() as usize;
        let gap = 2.0;
        let sw = ((line.w - (segs as f32 - 1.0) * gap) / segs as f32).max(2.0);
        for i in 0..segs {
            ui.p.fill(rect(line.x + i as f32 * (sw + gap), line.cy() - 2.5, sw, 5.0), 1.5, if i < lit { c.accent } else { c.track });
        }
    } else {
        ui.wavy_progress("home:media:seek", line, v, c.text.alpha(0.92), c.track, t.playing);
    }
    if t.can_seek && t.duration > 0.0 {
        let s = ui.spot(line, tr("Position"), 0.0, Act::Slide(Slide::Seek));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    }
    if t.duration > 0.0 {
        let times = a.cut_top(14.0);
        let rem = (t.duration - now).max(0.0) as i64;
        ui.text(&countdown(now as i64), rect(times.x, times.y, 56.0, times.h), 10.8, 400, c.dim);
        ui.right(&format!("-{}", countdown(rem)), rect(times.right() - 58.0, times.y, 58.0, times.h), 10.8, 400, c.dim);
    }
}

pub(super) fn transport_keys(
    ui: &mut Ui,
    keys: Rect,
    playing: bool,
    prev: Option<lumo_platform::media::Cmd>,
    toggle: Option<lumo_platform::media::Cmd>,
    next: Option<lumo_platform::media::Cmd>,
) {
    let c = ui.c;
    let m = keys.center(128.0, 32.0);
    let [p, k, n] = [0.0, 48.0, 96.0].map(|x| rect(m.x + x, m.y, 32.0, 32.0));
    if let Some(cmd) = prev {
        ui.icon_button(p, g::PREV, tr("Previous"), Act::Media(cmd));
    }
    if let Some(cmd) = toggle {
        ui.p.circle(k.cx(), k.cy(), 16.0, c.text);
        let ink = if c.dark { rgb(0x111114) } else { Color::WHITE };
        ui.p.icon(if playing { g::PAUSE } else { g::PLAY }, k, 14.0, ink);
        ui.spot(k, if playing { tr("Pause") } else { tr("Play") }, 16.0, Act::Media(cmd));
    }
    if let Some(cmd) = next {
        ui.icon_button(n, g::NEXT, tr("Next"), Act::Media(cmd));
    }
}

fn timer_card(ui: &mut Ui, r: Rect, expanded: bool, expand_t: f32) {
    let (st, c) = (ui.st, ui.c);
    let ring_col = match c.pack {
        lumo_core::color::Pack::Glow | lumo_core::color::Pack::Graphite | lumo_core::color::Pack::Poster => c.accent,
        _ => c.warn,
    };
    let solid_pebble = c.pack == lumo_core::color::Pack::Pebbles;
    if solid_pebble {
        ui.p.fill(r, c.card_radius, rgb(0x8b5cf6));
    } else {
        ui.card(r);
    }
    // Smoothly interpolated full-card hover lift (zero abrupt step or partial cutout!).
    let lift_t = expand_t.clamp(0.0, 1.0);
    if lift_t > 0.02 && !solid_pebble {
        let lift = if c.dark { Color::WHITE.alpha(0.038 * lift_t) } else { Color::BLACK.alpha(0.026 * lift_t) };
        ui.p.fill(r, c.card_radius, lift);
    }
    let fg = if solid_pebble { Color::WHITE } else { c.text };
    let sub_ring = if solid_pebble { Color::WHITE } else { ring_col };
    let track_col = if solid_pebble { Color::WHITE.alpha(0.24) } else { c.track };
    let inset_x = if r.w < 180.0 { 11.0 } else { 14.0 };
    let mut a = r.inset(inset_x, 12.0);
    let mut head = a.cut_top(22.0);
    ui.p.icon(g::TIMER, head.cut_left(18.0), 15.0, sub_ring);
    head.cut_left(6.0);
    // Emit full-card toggle spot FIRST (no split hover glow), then nested Reset/Cancel/Play/Preset spots SECOND!
    let card_spot = ui.spot(r, tr("Timer"), c.card_radius, Act::ToggleTimerPresets);
    card_spot.role = Role::Toggle(expanded);
    card_spot.glow = None;
    if st.timer.is_some() {
        let cancel_r = head.cut_right(24.0).center(22.0, 22.0);
        ui.p.circle(cancel_r.cx(), cancel_r.cy(), 11.0, track_col);
        ui.p.icon(g::CLOSE, cancel_r, 11.5, fg);
        ui.spot(cancel_r, tr("Cancel timer"), 11.0, Act::TimerCancel).tip = Some(tr("Cancel timer").into());
        head.cut_right(4.0);
        let reset_r = head.cut_right(24.0).center(22.0, 22.0);
        ui.p.circle(reset_r.cx(), reset_r.cy(), 11.0, track_col);
        ui.p.icon(g::UNDO, reset_r, 11.5, fg);
        ui.spot(reset_r, tr("Reset timer"), 11.0, Act::TimerReset).tip = Some(tr("Reset timer").into());
    }
    ui.text(tr("Timer"), head, 14.0, 700, fg);

    // Reserve the right preset lane smoothly for the dial while the card widens, then pop the 4
    // preset pills strictly IN PLACE at their settled `78 DIP` column (ZERO horizontal X-shift!).
    let show_presets = expanded && expand_t > 0.35 && a.w >= 196.0;
    let dial_area = if expanded {
        let reserve = (88.0 * expand_t).round();
        rect(a.x, a.y, (a.w - reserve).max(106.0), a.h)
    } else {
        a
    };
    let presets_rect = show_presets.then(|| rect(a.right() - 78.0, a.y, 78.0, a.h));

    // Sculptural circular Timer dial (`96..128 DIP`, `7.0 DIP` thick smooth stroke, ONE centered filled play/pause button).
    let side = dial_area.w.min(dial_area.h).clamp(96.0, 128.0);
    let dial = dial_area.center(side, side);
    let (frac, secs, paused, active) = match &st.timer {
        Some(t) => {
            let l = t.left().as_secs_f32();
            ((l / t.total.max(1) as f32).clamp(0.0, 1.0), l.ceil() as i64, t.paused.is_some(), true)
        }
        None => (0.42, st.cfg.home.focus_minutes * 60, true, false),
    };
    let ring_r = (side * 0.45).clamp(40.0, 56.0);
    let stroke = if c.pack == lumo_core::color::Pack::Ink { 2.8 } else { 7.0 };
    ui.p.ring(dial.cx(), dial.cy(), ring_r, stroke, frac, sub_ring, track_col);
    ui.spot(dial, tr("Timer"), side / 2.0, Act::ToggleTimerPresets).glow = None;
    ui.center(
        &countdown(secs),
        rect(dial.x, dial.cy() - 27.0, dial.w, 28.0),
        if show_presets || side < 112.0 { 19.0 } else { 22.0 },
        if c.pack == lumo_core::color::Pack::Ink { 300 } else { 700 },
        fg,
    );
    let btn = rect(dial.cx() - 16.0, dial.cy() + 7.0, 32.0, 32.0);
    ui.p.circle(btn.cx(), btn.cy(), 16.0, sub_ring);
    let ink = ink_on(sub_ring);
    let (label, act, is_pause) = if !active {
        (tr("Start timer"), Act::Timer(st.cfg.home.focus_minutes.max(1) * 60), false)
    } else if paused {
        (tr("Resume"), Act::TimerPause, false)
    } else {
        (tr("Pause"), Act::TimerPause, true)
    };
    if is_pause {
        ui.p.pause_bars((btn.cx(), btn.cy()), 5.8, ink);
    } else {
        ui.p.play_triangle((btn.cx(), btn.cy()), 6.6, ink);
    }
    ui.spot(btn, label, 16.0, act);

    // 4 sleek vertical stadium preset pills (`5 min`, `15 min`, `25 min`, `50 min`) popping cleanly
    // IN PLACE via `play::preset_pop_in` right of the dial (zero right-to-left drift!).
    if let Some(mut p_area) = presets_rect {
        p_area.cut_top(4.0);
        let presets: [(i64, String); 4] = [
            (5, format!("5 {}", tr("min"))),
            (15, format!("15 {}", tr("min"))),
            (25, format!("25 {}", tr("min"))),
            (50, format!("50 {}", tr("min"))),
        ];
        let gap = 6.0;
        let row_h = ((p_area.h - gap * 3.0) / 4.0).clamp(26.0, 34.0);
        for (ri, (mins, txt)) in presets.into_iter().enumerate() {
            let pr = p_area.cut_top(row_h);
            if ri < 3 {
                p_area.cut_top(gap);
            }
            let on = st.cfg.home.focus_minutes == mins;
            let bg = if on {
                if solid_pebble { Color::WHITE } else { ring_col.alpha(0.24) }
            } else if solid_pebble {
                Color::WHITE.alpha(0.16)
            } else {
                c.track
            };
            let pfg = if on {
                if solid_pebble { rgb(0x5b21b6) } else { ring_col }
            } else {
                fg
            };
            let rad = pr.h / 2.0;
            ui.out.sprites.push(Sprite {
                key: format!("timer:preset:{mins}"),
                r: pr,
                draw: Drawn::PresetPill { label: txt.clone(), bg, fg: pfg, radius: rad },
                magnify: false,
                delay_ms: ri as u32 * 22,
            });
            ui.spot(pr, &txt, rad, Act::TimerPreset(mins)).role = Role::Radio(on);
        }
    }
}

fn todo_card(ui: &mut Ui, r: Rect, compact: bool, expand_t: f32) {
    let (st, c) = (ui.st, ui.c);
    ui.card(r);
    let todo_focused = st.home_focus == HomeFocus::Todo;
    let lift_t = expand_t.clamp(0.0, 1.0);
    if lift_t > 0.02 {
        let lift = if c.dark { Color::WHITE.alpha(0.038 * lift_t) } else { Color::BLACK.alpha(0.026 * lift_t) };
        ui.p.fill(r, c.card_radius, lift);
    }
    let mut a = r.inset(if compact { 10.0 } else { 14.0 }, 12.0);
    let mut head = a.cut_top(22.0);
    ui.p.icon(g::TODO, head.cut_left(18.0), 15.5, c.good);
    head.cut_left(6.0);
    let open = st.todos.iter().filter(|t| !t.done).count();
    if open > 0 {
        ui.right(&open.to_string(), head.cut_right(22.0), 12.0, 700, c.dim);
    }
    ui.text(tr("To do"), head, 14.0, 700, c.text);
    let card_spot = ui.spot(
        r,
        tr("To do"),
        c.card_radius,
        Act::HomeFocus(if todo_focused { HomeFocus::None } else { HomeFocus::Todo }),
    );
    card_spot.role = Role::Toggle(todo_focused);
    card_spot.glow = None;
    a.cut_top(8.0);

    // Sleek recessed bottom "+ Add" pill (right-aligned submit button when typing).
    let mut add = a.cut_bottom(34.0);
    let focused = st.field == Some(Field::Todo);
    if focused && !st.draft(Field::Todo).trim().is_empty() {
        let sub_r = add.cut_right(30.0).center(28.0, 28.0);
        add.cut_right(4.0);
        ui.p.circle(sub_r.cx(), sub_r.cy(), 14.0, c.accent);
        ui.p.play_triangle((sub_r.cx(), sub_r.cy()), 5.2, c.on_accent);
        ui.spot(sub_r, tr("Add"), 14.0, Act::Submit(Field::Todo));
    }
    ui.field(add, Field::Todo, tr("Add"), Some(g::ADD), 12.5);
    a.cut_bottom(6.0);

    // Calm breathable empty space when 0 items (zero lonely floating icon/text clutter!).
    if st.todos.is_empty() {
        return;
    }
    let todo_font = if compact { 11.6 } else { 12.8 };
    for (i, t) in st.todos.iter().take(3).enumerate() {
        let mut row = a.cut_top(34.0);
        if row.h < 22.0 {
            break;
        }
        let cb_slot = row.cut_left(if compact { 18.0 } else { 22.0 });
        let cb = cb_slot.center(if compact { 15.0 } else { 17.0 }, if compact { 15.0 } else { 17.0 });
        ui.out.sprites.push(Sprite {
            key: format!("todo:chk:{}", t.id),
            r: cb,
            draw: Drawn::CheckDot {
                checked: t.done,
                bg: if t.done { c.good } else { c.faint },
                fg: ink_on(c.good),
            },
            magnify: false,
            delay_ms: 0,
        });
        row.cut_left(if compact { 5.0 } else { 7.0 });
        // Full-row hover FIRST, nested circular `×` button SECOND (zero partial cutout!).
        let full_row = rect(cb_slot.x - 2.0, row.y, (row.right() - cb_slot.x + 4.0).max(24.0), row.h);
        let s = ui.spot(full_row, &t.text, 8.0, Act::TodoDone(i));
        s.role = Role::Toggle(t.done);
        s.alt = Act::TodoDelete(i);
        if !compact {
            let del = row.cut_right(22.0).center(20.0, 20.0);
            ui.p.icon(g::CLOSE, del, 11.5, c.faint);
            ui.spot(del, tr("Delete"), 10.0, Act::TodoDelete(i));
        }
        ui.text(&t.text, row, todo_font, 600, if t.done { c.faint } else { c.text });
        if t.done {
            let tw = ui.p.measure(&t.text, todo_font, 600).min(row.w);
            ui.p.fill(rect(row.x, row.cy(), tw, 1.3), 0.65, c.faint);
        }
    }
}

fn telemetry_row(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let cols = r.columns(2, 12.0);
    // Memory thick-ring card with non-clipping compositor 0% -> target sweep on Home open.
    {
        let r = cols[0];
        ui.card(r);
        let v = if st.stats.mem_total > 0 { st.stats.mem_used as f32 / st.stats.mem_total as f32 } else { 0.0 };
        let mut a = r.inset(16.0, 12.0);
        let ring = a.cut_left(46.0).center(46.0, 46.0);
        let mem_col = if c.color_theme == lumo_core::color::ColorTheme::Monochrome { c.accent } else { rgb(0x38bdf8) };
        ui.ring_gauge("home:mem:ring", ring, 4.8, v, mem_col, c.track, 90);
        a.cut_left(14.0);
        ui.text(&percent(v), rect(a.x, a.y + 4.0, a.w, 22.0), 17.5, 700, c.text);
        ui.text(tr("Memory"), rect(a.x, a.y + 27.0, a.w, 17.0), 12.5, 500, c.dim);
        ui.spot(r, tr("Memory"), c.card_radius, Act::Open(What::Widget(Island::Memory)));
    }
    // Disk free thick-ring card with non-clipping compositor 0% -> target sweep on Home open.
    {
        let r = cols[1];
        ui.card(r);
        let d = st.stats.disks.first().cloned().unwrap_or_default();
        let used = if d.total > 0 { 1.0 - d.free as f32 / d.total as f32 } else { 0.0 };
        let free_frac = (1.0 - used).clamp(0.0, 1.0);
        let mut a = r.inset(16.0, 12.0);
        let ring = a.cut_left(46.0).center(46.0, 46.0);
        ui.ring_gauge("home:disk:ring", ring, 4.8, free_frac, c.good, c.track, 130);
        a.cut_left(14.0);
        let val = if d.total > 0 { bytes(d.free) } else { "—".into() };
        ui.text(&val, rect(a.x, a.y + 4.0, a.w, 22.0), 17.5, 700, c.text);
        ui.text(tr("Free space"), rect(a.x, a.y + 27.0, a.w, 17.0), 12.5, 500, c.dim);
        ui.spot(r, tr("Disk cleanup"), c.card_radius, Act::Open(What::Disk));
    }
}

fn week_strip(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.card(r);
    let monday = st.cfg.general.week_starts_monday;
    let active_day = st.selected_day;
    let first = active_day.week_start(monday);
    let today = st.today();
    let cell_r = c.control_radius.clamp(11.0, 15.0);
    // Crisp pure-white active day pill on dark (#FFFFFF / #0A0A0C ink), obsidian on light — ZERO inner underline!
    let active_bg = if c.dark { Color::WHITE } else { rgb(0x141418) };
    let inv = if c.dark { rgb(0x0a0a0c) } else { Color::WHITE };
    for (i, cell) in r.inset(7.0, 5.0).columns(7, 4.0).into_iter().enumerate() {
        let d = first.add(i as i64);
        let on = d == active_day;
        let wd = weekday_short(d.weekday()).trim_end_matches('.');
        let has_events = !st.agenda(d).is_empty();
        if on {
            let pill = cell.center((cell.w - 4.0).clamp(40.0, 48.0), cell.h);
            ui.p.fill(pill, cell_r, active_bg);
            ui.center(wd, rect(pill.x, pill.y + 5.0, pill.w, 15.0), 11.2, 600, inv.alpha(0.72));
            ui.center(&d.d.to_string(), rect(pill.x, pill.y + 21.0, pill.w, 22.0), 16.5, 700, inv);
        } else {
            if d == today {
                ui.p.stroke(cell.center((cell.w - 4.0).clamp(40.0, 48.0), cell.h), cell_r, 1.3, c.accent);
            }
            ui.center(wd, rect(cell.x, cell.y + 5.0, cell.w, 15.0), 11.2, 500, c.faint);
            ui.center(&d.d.to_string(), rect(cell.x, cell.y + 21.0, cell.w, 22.0), 16.0, 700, c.text);
            if has_events {
                ui.p.circle(cell.cx(), cell.bottom() - 4.0, 1.8, c.accent);
            }
        }
        let act = if on { Act::Month } else { Act::SelectDay(d) };
        ui.spot(cell, &long_date(d), cell_r, act).role = Role::Radio(on);
    }
}

fn rows(st: &State, t: Tab) -> usize {
    match t {
        Tab::Stash => st.stash.items.len(),
        Tab::Todo => st.todos.len(),
        Tab::Notes => st.notes.len(),
    }
}
fn row_height(t: Tab) -> f32 {
    match t {
        Tab::Stash => 46.0,
        Tab::Todo => 36.0,
        Tab::Notes => 62.0,
    }
}
pub fn ago(st: &State, utc: i64) -> String {
    let s = (super::bar::utc(st) - utc).max(0);
    match s {
        0..=59 => tr("now").into(),
        60..=3599 => format!("{} {}", s / 60, tr("min")),
        3600..=86399 => format!("{} {}", s / 3600, tr("h")),
        _ => lumo_core::i18n::plural((s / 86400) as u64, "day", "days"),
    }
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(t) = st.home_drawer else { return };
    let mut a = ui.p.area();
    let h = row_height(t);
    match t {
        Tab::Stash => {
            for i in &st.stash.items {
                let mut r = a.cut_top(h);
                let hit = rect(r.x, r.y + 1.0, r.w, h - 2.0);
                let title = super::clips::title(i);
                let sub = if matches!(i.kind, StashKind::Code { .. }) { super::clips::about(i) } else { String::new() };
                let s = ui.spot(hit, &format!("{}: {title}", tr("Copy")), 12.0, Act::StashCopy(i.id));
                s.alt = Act::Open(What::Menu(Menu::Stash(i.id)));
                s.take = Some(i.id);
                r.cut_left(6.0);
                super::clips::tile(ui, i, r.cut_left(34.0).center(34.0, 34.0), 9.0);
                r.cut_left(10.0);
                ui.icon_button(r.cut_right(30.0).center(28.0, 28.0), g::CLOSE, tr("Delete"), Act::StashDelete(i.id));
                if i.pinned {
                    ui.p.icon(g::PIN, r.cut_right(20.0), 12.0, c.accent);
                }
                ui.right(&ago(st, i.at), r.cut_right(58.0), 11.5, 400, c.faint);
                r.cut_right(8.0);
                if sub.is_empty() {
                    ui.text(&title, r, 13.0, 400, c.text);
                } else {
                    ui.text(&title, rect(r.x, r.y + 5.0, r.w, 20.0), 14.0, 600, c.text);
                    ui.text(&sub, rect(r.x, r.y + 24.0, r.w, 16.0), 11.5, 400, c.dim);
                }
            }
            let [more, clear] = a.center(a.w.min(340.0), 28.0).columns(2, 8.0)[..] else { return };
            ui.button(more, None, tr("Show everything"), Kind::Quiet, Act::Open(What::Clips));
            ui.button(clear, None, tr("Clear everything"), Kind::Quiet, Act::StashClear);
        }
        Tab::Todo => {
            for (i, t) in st.todos.iter().enumerate() {
                let mut r = a.cut_top(h);
                let hit = rect(r.x, r.y + 1.0, (r.w - 34.0).max(40.0), h - 2.0);
                let s = ui.spot(hit, &t.text, 10.0, Act::TodoDone(i));
                s.role = Role::Toggle(t.done);
                r.cut_left(8.0);
                let b = r.cut_left(20.0).center(18.0, 18.0);
                ui.out.sprites.push(Sprite {
                    key: format!("todo:drawer:{}", t.id),
                    r: b,
                    draw: Drawn::CheckDot {
                        checked: t.done,
                        bg: if t.done { c.good } else { c.faint },
                        fg: ink_on(c.good),
                    },
                    magnify: false,
                    delay_ms: 0,
                });
                r.cut_left(10.0);
                ui.icon_button(r.cut_right(30.0).center(26.0, 26.0), g::CLOSE, tr("Delete"), Act::TodoDelete(i));
                ui.text(&t.text, r, 13.0, 400, if t.done { c.faint } else { c.text });
                if t.done {
                    let tw = ui.p.measure(&t.text, 13.0, 400).min(r.w);
                    ui.p.fill(rect(r.x, r.cy(), tw, 1.2), 0.6, c.faint);
                }
            }
        }
        Tab::Notes => {
            for n in &st.notes {
                let mut r = a.cut_top(h);
                let hit = rect(r.x, r.y + 1.0, r.w, h - 2.0);
                ui.spot(hit, &format!("{}: {}. {}", n.app, n.title, n.body), 12.0, Act::NoteOpen(n.id));
                r.cut_left(8.0);
                ui.sender(n, r.cut_left(34.0).center(32.0, 32.0));
                r.cut_left(10.0);
                ui.icon_button(r.cut_right(30.0).center(28.0, 28.0), g::CLOSE, tr("Dismiss"), Act::NoteDismiss(n.id));
                ui.right(&ago(st, n.at), rect(r.right() - 60.0, r.y + 8.0, 56.0, 16.0), 11.5, 400, c.faint);
                ui.text(&n.title, rect(r.x, r.y + 6.0, r.w - 64.0, 20.0), 13.0, 600, c.text);
                let body = if n.body.is_empty() { n.app.clone() } else { n.body.replace('\n', " ") };
                ui.p.text(&body, rect(r.x, r.y + 25.0, r.w, 32.0), lumo_compose::TextStyle { size: 12.0, weight: 400, align: Align::Left, color: c.dim, wrap: true });
            }
            ui.button(a.center(170.0, 28.0), None, tr("Clear everything"), Kind::Quiet, Act::NotesClear);
        }
    }
}

fn calendar_expanded(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let monday = st.cfg.general.week_starts_monday;
    let today = st.today();
    let mut head = a.cut_top(32.0);
    let step = |n: i64| Act::Day(st.day.add_months(n as i32));
    ui.icon_button(head.cut_right(28.0).center(26.0, 26.0), g::RIGHT, tr("Later"), step(1));
    ui.icon_button(head.cut_right(28.0).center(26.0, 26.0), g::LEFT, tr("Earlier"), step(-1));
    if st.day != today {
        ui.button(head.cut_right(64.0).inset(2.0, 2.0), None, tr("Today"), Kind::Normal, Act::Day(today));
    }
    let title = lumo_core::i18n::month_year(st.day);
    let w = ui.p.measure(&title, 14.0, 600) + 32.0;
    let mut t = head.cut_left(w);
    ui.spot(t.inset(-4.0, 2.0), tr("Whole month"), 9.0, Act::Month).role = Role::Toggle(st.month);
    ui.p.icon(g::UP, t.cut_right(18.0), 10.0, c.dim);
    ui.text(&title, t, 14.0, 600, c.text);

    let first = lumo_core::date::Date::new(st.day.y, st.day.m, 1).week_start(monday);
    let names = a.cut_top(22.0).columns(7, 4.0);
    for (i, r) in names.into_iter().enumerate() {
        ui.center(weekday_short(first.add(i as i64).weekday()).trim_end_matches('.'), r, 11.0, 400, c.faint);
    }
    for week in 0..weeks(st) {
        for (i, r) in a.cut_top(38.0).inset(0.0, 1.0).columns(7, 4.0).into_iter().enumerate() {
            let d = first.add((week * 7 + i) as i64);
            let on = d == st.day;
            let q = r.center(34.0, 34.0);
            if on {
                ui.p.fill(q, 11.0, c.text);
            } else if d == today {
                ui.p.stroke(q, 11.0, 1.5, c.accent);
            }
            let inv = ink_on(c.text);
            let col = if on {
                inv
            } else if d.m != st.day.m {
                c.faint
            } else {
                c.text
            };
            ui.center(&d.d.to_string(), rect(q.x, q.y - 1.0, q.w, q.h - 4.0), 13.0, 600, col);
            for k in 0..st.agenda(d).len().min(3) {
                let n = st.agenda(d).len().min(3) as f32;
                ui.p.circle(q.cx() + (k as f32 - (n - 1.0) / 2.0) * 5.0, q.bottom() - 5.5, 1.6, if on { inv } else { c.accent });
            }
            ui.spot(q, &long_date(d), 11.0, Act::Day(d)).role = Role::Radio(on);
        }
    }
    a.cut_top(8.0);
    let list = st.agenda(st.day);
    if list.is_empty() {
        ui.text(tr("Nothing planned"), a.cut_top(38.0).inset(4.0, 0.0), 12.5, 400, c.dim);
    }
    for (i, (start, end, title, place, own)) in list.iter().take(4).enumerate() {
        let mut r = a.cut_top(38.0).inset(0.0, 2.0);
        ui.p.fill(r, 11.0, c.card);
        let all_day = end - start >= 86400 || minutes(*start) == 0 && (own.is_some() || end > start && minutes(*end) == 0);
        let past = if all_day { st.day < today } else { *end.max(start) < st.now };
        ui.p.fill(rect(r.x + 7.0, r.y + 8.0, 3.0, r.h - 16.0), 1.5, if past { c.faint } else { c.accent });
        r.cut_left(18.0);
        let when = if all_day { tr("All day").to_string() } else { clock(minutes(*start), st.h24()) };
        ui.text(&when, r.cut_left(60.0), 12.0, 600, c.dim);
        if let Some(k) = own {
            ui.icon_button(r.cut_right(30.0).center(24.0, 24.0), g::CLOSE, tr("Delete"), Act::EventDelete(*k));
        }
        if i == 3 && list.len() > 4 {
            ui.right(&format!("+{}", list.len() - 4), r.cut_right(32.0).inset(4.0, 0.0), 11.5, 600, c.dim);
        }
        let w = ui.p.measure(title, 12.5, 400).min(r.w);
        ui.text(title, r, 12.5, 400, if past { c.dim } else { c.text });
        if !place.is_empty() && r.w - w > 60.0 {
            ui.text(place, rect(r.x + w + 10.0, r.y, r.w - w - 18.0, r.h), 11.5, 400, c.faint);
        }
    }
    a.cut_top(8.0);
    let hint = if st.day == today { tr("Add to today: lunch 13:00") } else { tr("Add to this day: lunch 13:00") };
    ui.field(a.cut_top(38.0), Field::Agenda, hint, Some(g::ADD), 12.5);
}

/// Sleek interactive switcher pill bar shown at the top of `What::Music` and `What::Call`
/// whenever 2+ live activities (calls, recordings, SMTC players) are running simultaneously.
pub(super) fn draw_activity_switcher(ui: &mut Ui, a: &mut Rect) -> bool {
    let (st, c) = (ui.st, ui.c);
    let entries = st.live_activities();
    if entries.len() < 2 {
        return false;
    }
    let bar = a.cut_top(34.0);
    ui.p.fill(bar, 12.0, c.well);
    let count = entries.len().min(4);
    for (entry, cell) in entries.into_iter().take(count).zip(bar.inset(3.0, 3.0).columns(count, 4.0)) {
        if entry.active {
            ui.p.fill(cell, 9.0, c.raised);
            ui.p.stroke(cell, 9.0, 1.0, c.accent.alpha(0.36));
        }
        let mut inner = cell.inset(7.0, 0.0);
        let ic = inner.cut_left(16.0).center(15.0, 15.0);
        let bmp = (!entry.icon_key.is_empty() && !entry.icon_key.starts_with("demo:"))
            .then(|| st.icon(&entry.icon_key))
            .flatten();
        if let Some(b) = bmp {
            ui.p.image_fit(&b, ic, 1.0);
        } else {
            let gl = match &entry.pick {
                ActivityPick::Call => g::PHONE,
                ActivityPick::Recording => g::RECORD,
                ActivityPick::Media(_) => g::SPACE_MUSIC,
            };
            ui.p.icon(gl, ic, 13.0, if entry.active { c.accent } else { c.dim });
        }
        inner.cut_left(5.0);
        let short = fit_text_one_line(ui, &entry.label, inner.w, 11.5, if entry.active { 700 } else { 600 });
        ui.text(&short, inner, 11.5, if entry.active { 700 } else { 600 }, if entry.active { c.text } else { c.dim });
        ui.spot(cell, &entry.label, 9.0, Act::SelectActivity(entry.pick)).role = Role::Radio(entry.active);
    }
    true
}

fn fit_text_one_line(ui: &Ui, s: &str, max_w: f32, size: f32, weight: u16) -> String {
    let budget = (max_w - 2.0).max(8.0);
    if ui.p.measure(s, size, weight) <= budget {
        return s.to_string();
    }
    let ell = "…";
    let ell_w = ui.p.measure(ell, size, weight);
    let mut cut = 0usize;
    for (idx, ch) in s.char_indices() {
        let end = idx + ch.len_utf8();
        if ui.p.measure(&s[..end], size, weight) + ell_w <= budget {
            cut = end;
        } else {
            break;
        }
    }
    if cut > 0 {
        format!("{}…", s[..cut].trim_end())
    } else {
        ell.to_string()
    }
}

/// Expanded Music Player supporting all 7 flagship `MusicStyle` layouts and real-time
/// smooth-scrolling Synced Lyrics (`st.lyrics_open`).
pub fn music_size(st: &State, ctx: Ctx) -> (f32, f32) {
    use lumo_core::config::MusicStyle;
    let switcher_h: f32 = if st.live_activities().len() >= 2 { 44.0 } else { 0.0 };
    if st.lyrics_open {
        return (360.0f32.min(ctx.w - 24.0), (528.0 + switcher_h).min(ctx.h - 24.0));
    }
    let (w, h): (f32, f32) = match st.cfg.look.music_style {
        MusicStyle::Vinyl => (432.0, 232.0 + switcher_h),
        MusicStyle::Mini => (392.0, 152.0 + switcher_h),
        MusicStyle::Ink => (368.0, 344.0 + switcher_h),
        MusicStyle::TintedCards => (376.0, 388.0 + switcher_h),
        MusicStyle::Pebbles => (376.0, 372.0 + switcher_h),
        MusicStyle::Poster => (368.0, 444.0 + switcher_h),
        MusicStyle::Original => (360.0, 528.0 + switcher_h),
    };
    (w.min(ctx.w - 24.0), h.min(ctx.h - 24.0))
}

pub fn draw_music(ui: &mut Ui) {
    use lumo_core::config::MusicStyle;
    ui.out.entrance = Some(Entrance::card(0));
    if ui.st.lyrics_open {
        return draw_music_lyrics(ui);
    }
    match ui.st.cfg.look.music_style {
        MusicStyle::Original => draw_music_original(ui),
        MusicStyle::Pebbles => draw_music_pebbles(ui),
        MusicStyle::Poster => draw_music_poster(ui),
        MusicStyle::Ink => draw_music_ink(ui),
        MusicStyle::TintedCards => draw_music_tinted(ui),
        MusicStyle::Vinyl => draw_music_vinyl(ui),
        MusicStyle::Mini => draw_music_mini(ui),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_music_seek(ui: &mut Ui, key: &str, line: Rect, v: f32, active_col: Color, track_col: Color, playing: bool, can_seek: bool, has_dur: bool) {
    ui.wavy_progress(key, line, v, active_col, track_col, playing);
    if can_seek && has_dur {
        let s = ui.spot(line, tr("Position"), 0.0, Act::Slide(Slide::Seek));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    }
}

fn draw_music_surface(ui: &Ui, full: Rect, tint: Color) {
    let c = ui.c;
    let rad = super::radius(ui.st, &What::Music, full.h);
    if c.dark {
        let top = tint.mix(rgb(0x0d0d11), 0.84);
        let bot = rgb(0x0b0b0f).mix(tint, 0.06);
        ui.p.fill_gradient(full, rad, &[(0.0, top), (1.0, bot)], false);
    } else {
        let top = tint.mix(rgb(0xfafafd), 0.88);
        let bot = c.solid;
        ui.p.fill_gradient(full, rad, &[(0.0, top), (1.0, bot)], false);
    }
}

/// Shared bottom controls stack for Original, Live Video, and Synced Lyrics modes:
/// M3 `WavyBar` seek + timestamps, centered Prev/Play-Pause/Next, volume bar, and 3-icon footer.
fn draw_music_bottom_controls(ui: &mut Ui, a: &mut Rect, t: &lumo_platform::media::Track, seek_key: &str, allow_lyrics: bool) {
    use lumo_platform::media::Cmd;
    let (st, c) = (ui.st, ui.c);
    let now = t.now();
    let v = if t.duration > 0.0 { (now / t.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    draw_music_seek(ui, seek_key, a.cut_top(16.0), v, c.text, c.track, t.playing, t.can_seek, t.duration > 0.0);
    let times = a.cut_top(16.0);
    if t.duration > 0.0 {
        let rem = (t.duration - now).max(0.0) as i64;
        ui.text(&countdown(now as i64), rect(times.x, times.y, 60.0, times.h), 11.5, 500, c.dim);
        ui.right(&format!("-{}", countdown(rem)), rect(times.right() - 60.0, times.y, 60.0, times.h), 11.5, 500, c.dim);
    }
    a.cut_top(6.0);

    // Bold centered transport keys: Prev — Play/Pause — Next.
    let ctrl = a.cut_top(48.0).center(196.0, 48.0);
    let prev_r = rect(ctrl.x, ctrl.cy() - 22.0, 44.0, 44.0);
    let play_r = rect(ctrl.cx() - 25.0, ctrl.cy() - 25.0, 50.0, 50.0);
    let next_r = rect(ctrl.right() - 44.0, ctrl.cy() - 22.0, 44.0, 44.0);
    if t.can_prev {
        ui.p.icon(g::PREV, prev_r, 22.0, c.text);
        ui.spot(prev_r, tr("Previous"), 22.0, Act::Media(Cmd::Prev));
    } else {
        ui.p.icon(g::PREV, prev_r, 22.0, c.faint);
    }
    ui.p.icon(if t.playing { g::PAUSE } else { g::PLAY }, play_r, 28.0, c.text);
    ui.spot(play_r, if t.playing { tr("Pause") } else { tr("Play") }, 25.0, Act::Media(Cmd::Toggle));
    if t.can_next {
        ui.p.icon(g::NEXT, next_r, 22.0, c.text);
        ui.spot(next_r, tr("Next"), 22.0, Act::Media(Cmd::Next));
    } else {
        ui.p.icon(g::NEXT, next_r, 22.0, c.faint);
    }
    a.cut_top(8.0);

    // Clean GPU volume bar.
    let mut vol = a.cut_top(22.0);
    let mute_r = vol.cut_left(22.0);
    ui.p.icon(volume_glyph(st), mute_r, 14.5, c.dim);
    ui.spot(mute_r, tr("Mute"), 11.0, Act::Mute);
    let hi_r = vol.cut_right(22.0);
    ui.p.icon(g::VOLUME[3], hi_r, 14.5, c.dim);
    let sv = if st.sound.muted { 0.0 } else { st.sound.volume };
    let vline = vol.inset(8.0, 0.0);
    let vbar = rect(vline.x, vline.cy() - 2.5, vline.w, 5.0);
    ui.p.fill(vbar, 2.5, c.track);
    let vfw = if sv <= 0.005 { 0.0 } else { (vbar.w * sv).clamp(5.0, vbar.w) };
    if vfw > 0.0 {
        ui.out.sprites.push(Sprite {
            key: "music:vol:fill".into(),
            r: rect(vbar.x, vbar.y, vfw, vbar.h),
            draw: Drawn::Dot(c.text.alpha(0.92)),
            magnify: false,
            delay_ms: 0,
        });
    }
    let vs = ui.spot(vline, tr("Volume"), 0.0, Act::Slide(Slide::Volume));
    vs.role = Role::Slider;
    vs.glow = None;
    vs.value = sv;

    a.cut_top(8.0);
    // 3-icon utility footer: Lyrics (left), Sound/Output (center), Open App (right).
    let foot = a.cut_top(34.0);
    let cols = foot.columns(3, 8.0);
    if allow_lyrics {
        let lyr_r = cols[0].center(34.0, 34.0);
        if st.lyrics_open {
            ui.p.circle(lyr_r.cx(), lyr_r.cy(), 17.0, c.accent.alpha(0.22));
        }
        ui.p.icon(g::LYRICS, lyr_r, 17.5, if st.lyrics_open { c.accent } else { c.dim });
        let ls = ui.spot(lyr_r, tr("Lyrics"), 17.0, Act::ToggleLyrics);
        ls.role = Role::Toggle(st.lyrics_open);
        ls.tip = Some(tr("Lyrics").into());
    } else if t.sources > 1 {
        let sw_r = cols[0].center(34.0, 34.0);
        ui.icon_button(sw_r, g::CAST, tr("Another player"), Act::Media(Cmd::NextSource)).tip = Some(tr("Another player").into());
    }
    let snd_r = cols[1].center(34.0, 34.0);
    ui.icon_button(snd_r, g::HEADPHONES, tr("Sound"), Act::Open(What::Quick(Quick::Sound))).tip = Some(tr("Sound").into());
    let open_r = cols[2].center(34.0, 34.0);
    if !t.app.is_empty() {
        ui.icon_button(open_r, g::EXTERNAL, tr("Open"), Act::OpenMediaApp).tip = Some(tr("Open").into());
    }
}

/// Clean gallery-framed Flagship Music Player (`ef11f246.jpg`).
fn draw_music_original(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let full = ui.p.area();
    let tint = music_color(st);
    draw_music_surface(ui, full, tint);

    let mut a = full.inset(20.0, 16.0);
    if draw_activity_switcher(ui, &mut a) {
        a.cut_top(10.0);
    }

    let Some(t) = &st.track else {
        let back = a.cut_top(32.0).cut_left(32.0);
        ui.p.circle(back.cx(), back.cy(), 16.0, c.card);
        ui.p.icon(g::LEFT, back, 15.0, c.text);
        ui.spot(back, tr("Back"), 16.0, Act::Open(What::Home));
        ui.empty(a, g::SPEAKER, tr("Nothing is playing"), "");
        return;
    };

    // Gallery-framed 280×280 DIP square cover (clicking cover toggles line-by-line synced lyrics!).
    let art_slot = a.cut_top(280.0);
    let art = art_slot.center(280.0, 280.0);
    // Subtle soft glow behind album cover.
    ui.p.fill(art.inset(-2.0, -2.0), 20.0, tint.alpha(if c.dark { 0.14 } else { 0.10 }));
    match &st.cover {
        Some(k) => ui.p.image(&k.1, art, 18.0, 1.0),
        None => {
            ui.p.fill_gradient(art, 18.0, &[(0.0, c.card.mix(tint, 0.25)), (1.0, c.card)], false);
            ui.p.icon(g::SPACE_MUSIC, art, 54.0, c.dim);
        }
    }
    ui.p.stroke(art, 18.0, 1.0, if c.dark { Color::WHITE.alpha(0.10) } else { c.line });
    ui.spot(art, tr("Lyrics"), 18.0, Act::ToggleLyrics).glow = None;

    // Subtle floating Back circle tucked cleanly inside top-left corner of the card.
    let back = rect(art.x + 8.0, art.y + 8.0, 30.0, 30.0);
    ui.p.circle(back.cx(), back.cy(), 15.0, Color::BLACK.alpha(0.42));
    ui.p.icon(g::LEFT, back, 14.0, Color::WHITE);
    ui.spot(back, tr("Back"), 15.0, Act::Open(What::Home)).tip = Some(tr("Back").into());

    a.cut_top(14.0);
    let title_s = fit_text_one_line(ui, &t.title, a.w, 17.5, 700);
    ui.enter_heading("music:hdr:title", title_s, a.cut_top(24.0), 17.5, 700, c.text, Align::Left);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    let artist_s = fit_text_one_line(ui, artist, a.w, 13.5, 500);
    ui.enter_text_line("music:hdr:artist", artist_s, a.cut_top(19.0), 13.5, 500, c.dim, Align::Left, 1);
    a.cut_top(12.0);

    draw_music_bottom_controls(ui, &mut a, t, "music:orig:seek", true);
}

/// Synced Line-by-Line Lyrics View:
/// Compact 44×44 cover chip + real-time GPU-gliding `Body` (`ui.out.auto_scroll_y`) + bottom controls.
fn draw_music_lyrics(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let full = ui.p.area();
    let tint = music_color(st);
    draw_music_surface(ui, full, tint);

    let mut a = full.inset(20.0, 16.0);
    if draw_activity_switcher(ui, &mut a) {
        a.cut_top(10.0);
    }

    let Some(t) = &st.track else {
        ui.empty(a, g::LYRICS, tr("Nothing is playing"), "");
        return;
    };

    // Compact 44×44 cover chip header.
    let mut head = a.cut_top(46.0);
    let cover = head.cut_left(44.0).center(44.0, 44.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, cover, 10.0, 1.0),
        None => {
            ui.p.fill(cover, 10.0, c.card);
            ui.p.icon(g::SPACE_MUSIC, cover, 20.0, c.accent);
        }
    }
    ui.p.stroke(cover, 10.0, 1.0, c.line);
    ui.spot(cover, tr("Back"), 10.0, Act::ToggleLyrics).tip = Some(tr("Back").into());
    head.cut_left(12.0);

    let close_r = head.cut_right(30.0).center(28.0, 28.0);
    ui.p.circle(close_r.cx(), close_r.cy(), 14.0, c.card);
    ui.p.icon(g::CLOSE, close_r, 13.5, c.text);
    ui.spot(close_r, tr("Close"), 14.0, Act::ToggleLyrics).tip = Some(tr("Close").into());
    head.cut_right(8.0);

    let title_s = fit_text_one_line(ui, &t.title, head.w, 15.5, 700);
    ui.enter_heading("music:lyr:title", title_s, rect(head.x, head.y + 4.0, head.w, 20.0), 15.5, 700, c.text, Align::Left);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    let artist_s = fit_text_one_line(ui, artist, head.w, 12.5, 500);
    ui.enter_text_line("music:lyr:artist", artist_s, rect(head.x, head.y + 24.0, head.w, 18.0), 12.5, 500, c.dim, Align::Left, 1);

    a.cut_top(12.0);

    // Reserve exact bottom control stack height (`16 + 16 + 6 + 48 + 8 + 22 + 8 + 34 = 158 DIP`) first.
    let mut bottom = a.cut_bottom(158.0);
    a.cut_bottom(10.0);

    if st.lyrics_loading {
        let box_r = a.center((a.w - 32.0).min(240.0), 90.0);
        ui.p.icon(g::LYRICS, rect(box_r.x, box_r.y, box_r.w, 26.0), 22.0, c.accent);
        ui.center(tr("Loading lyrics…"), rect(box_r.x, box_r.y + 32.0, box_r.w, 20.0), 13.5, 700, c.text);
        let wave_r = rect(box_r.x + 12.0, box_r.y + 60.0, (box_r.w - 24.0).max(80.0), 16.0);
        ui.wavy_progress("music:lyr:load", wave_r, -1.0, c.accent, c.track, true);
    } else if let Some(lyrics) = &st.lyrics {
        if lyrics.instrumental {
            ui.empty(a, g::SPACE_MUSIC, tr("Instrumental track"), "");
        } else if !lyrics.synced.is_empty() {
            let (heights, total_h) = synced_lyrics_layout(ui, lyrics, t, a.w);
            let active = st.lyrics_line.or_else(|| lyrics.active_line(t.now())).unwrap_or(0).min(lyrics.synced.len() - 1);
            let top_pad = 12.0;
            let active_y: f32 = top_pad + heights.iter().take(active).sum::<f32>();
            let active_mid = active_y + heights[active] * 0.5;
            let target_scroll = (active_mid - a.h * 0.34).clamp(0.0, (total_h - a.h).max(0.0));
            ui.out.body = Some((a, total_h.max(a.h)));
            ui.out.auto_scroll_y = Some(target_scroll);
        } else if !lyrics.plain.is_empty() {
            let total_h: f32 = lyrics
                .plain
                .iter()
                .map(|line| {
                    if line.trim().is_empty() {
                        12.0
                    } else {
                        ui.p.height(line, 14.5, 500, (a.w - 16.0).max(80.0)).ceil() + 10.0
                    }
                })
                .sum::<f32>()
                + 16.0;
            ui.out.body = Some((a, total_h.max(a.h)));
        } else {
            ui.empty(a, g::LYRICS, tr("No lyrics found"), "");
        }
    } else {
        ui.empty(a, g::LYRICS, tr("No lyrics found"), "");
    }

    draw_music_bottom_controls(ui, &mut bottom, t, "music:lyr:seek", true);
}

fn synced_lyrics_layout(ui: &Ui, lyrics: &lumo_platform::lyrics::Lyrics, t: &lumo_platform::media::Track, body_w: f32) -> (Vec<f32>, f32) {
    let active = ui.st.lyrics_line.or_else(|| lyrics.active_line(t.now())).unwrap_or(0).min(lyrics.synced.len().saturating_sub(1));
    let inner_w = (body_w - 16.0).max(80.0);
    let heights: Vec<f32> = lyrics
        .synced
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let (sz, wt) = if i == active { (16.5, 700) } else { (14.5, 500) };
            let txt = if l.text.trim().is_empty() { "♪" } else { l.text.as_str() };
            ui.p.height(txt, sz, wt, inner_w).ceil() + 14.0
        })
        .collect();
    let total_h = 12.0 + heights.iter().sum::<f32>() + 80.0;
    (heights, total_h)
}

/// Scrollable synced & plain lyrics body (smooth GPU auto-scroll driven by `ui.out.auto_scroll_y`).
pub fn music_body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    if !st.lyrics_open {
        return;
    }
    let Some(lyrics) = &st.lyrics else { return };
    if !lyrics.synced.is_empty() {
        let Some(t) = &st.track else { return };
        let area = ui.p.area();
        let active = st.lyrics_line.or_else(|| lyrics.active_line(t.now())).unwrap_or(0).min(lyrics.synced.len() - 1);
        let (heights, _) = synced_lyrics_layout(ui, lyrics, t, area.w);
        let mut y = area.y + 12.0;
        for (i, (line, &lh)) in lyrics.synced.iter().zip(heights.iter()).enumerate() {
            let row = rect(area.x, y, area.w, lh);
            y += lh;
            let is_active = i == active;
            let (sz, wt, alpha) = if is_active {
                (16.5, 700, 1.0)
            } else if i < active {
                let dist = (active - i) as f32;
                (14.5, 500, (0.42 - (dist - 1.0) * 0.06).clamp(0.20, 0.42))
            } else {
                let dist = (i - active) as f32;
                (14.5, 500, (0.64 - (dist - 1.0) * 0.08).clamp(0.22, 0.64))
            };
            let txt = if line.text.trim().is_empty() { "♪" } else { line.text.as_str() };
            ui.p.text(
                txt,
                row.inset(8.0, 6.0),
                lumo_compose::TextStyle { size: sz, weight: wt, align: Align::Left, color: c.text.alpha(alpha), wrap: true },
            );
            if t.can_seek {
                let s = ui.spot(row, txt, 10.0, Act::SeekTo(line.time));
                s.role = Role::Radio(is_active);
            }
        }
        return;
    }
    if lyrics.plain.is_empty() {
        return;
    }
    let mut a = ui.p.area().inset(8.0, 6.0);
    for line in &lyrics.plain {
        if line.trim().is_empty() {
            a.cut_top(12.0);
            continue;
        }
        let h = ui.p.height(line, 14.5, 500, a.w).ceil() + 10.0;
        let r = a.cut_top(h);
        ui.para(line, r, 14.5, c.text.alpha(0.84));
    }
}

fn draw_music_pebbles(ui: &mut Ui) {
    use lumo_platform::media::Cmd;
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(16.0, 16.0);
    if draw_activity_switcher(ui, &mut a) {
        a.cut_top(10.0);
    }
    let mut head = a.cut_top(34.0);
    a.cut_top(10.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 15.0, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Home));
    head.cut_left(10.0);
    let lyr = head.cut_right(32.0).center(30.0, 30.0);
    ui.icon_button(lyr, g::LYRICS, tr("Lyrics"), Act::ToggleLyrics).tip = Some(tr("Lyrics").into());
    head.cut_right(6.0);
    ui.text(tr("Music"), head, 17.0, 700, c.text);
    let Some(t) = &st.track else { return ui.empty(a, g::SPACE_MUSIC, tr("Nothing is playing"), ""); };

    let top_card = a.cut_top(112.0);
    a.cut_top(10.0);
    ui.card(top_card);
    let mut tc = top_card.inset(12.0, 12.0);
    let art = tc.cut_left(88.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, art, 18.0, 1.0),
        None => {
            ui.p.fill(art, 18.0, c.accent.alpha(0.22));
            ui.p.icon(g::SPACE_MUSIC, art, 30.0, c.accent);
        }
    }
    tc.cut_left(14.0);
    ui.text(&t.title, rect(tc.x, tc.y + 18.0, tc.w, 26.0), 18.0, 700, c.text);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    ui.text(artist, rect(tc.x, tc.y + 46.0, tc.w, 20.0), 13.0, 500, c.dim);

    let ctrl = a.cut_top(58.0);
    a.cut_top(12.0);
    let mut cr = ctrl;
    let prev = cr.cut_left(58.0);
    cr.cut_left(10.0);
    let next = cr.cut_right(58.0);
    cr.cut_right(10.0);
    ui.p.fill(prev, 29.0, c.card);
    ui.p.icon(g::PREV, prev, 20.0, c.text);
    if t.can_prev {
        ui.spot(prev, tr("Previous"), 29.0, Act::Media(Cmd::Prev));
    }
    ui.p.fill(cr, 29.0, c.accent);
    ui.p.icon(if t.playing { g::PAUSE } else { g::PLAY }, cr, 22.0, c.on_accent);
    ui.spot(cr, if t.playing { tr("Pause") } else { tr("Play") }, 29.0, Act::Media(Cmd::Toggle));
    ui.p.fill(next, 29.0, c.card);
    ui.p.icon(g::NEXT, next, 20.0, c.text);
    if t.can_next {
        ui.spot(next, tr("Next"), 29.0, Act::Media(Cmd::Next));
    }

    let now = t.now();
    let v = if t.duration > 0.0 { (now / t.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let seek_card = a.cut_top(40.0);
    a.cut_top(10.0);
    ui.card(seek_card);
    let mut sr = seek_card.inset(14.0, 0.0);
    let num = countdown(now as i64);
    let nw = ui.p.measure(&num, 12.0, 700).ceil() + 8.0;
    ui.text(&num, sr.cut_left(nw), 12.0, 700, c.dim);
    if t.duration > 0.0 {
        let rem = format!("-{}", countdown((t.duration - now).max(0.0) as i64));
        let rw = ui.p.measure(&rem, 12.0, 600).ceil() + 8.0;
        ui.right(&rem, sr.cut_right(rw), 12.0, 600, c.dim);
    }
    draw_music_seek(ui, "music:pebbles:seek", sr.center(sr.w, 14.0), v, c.accent, c.track, t.playing, t.can_seek, t.duration > 0.0);
    let sv = if st.sound.muted { 0.0 } else { st.sound.volume };
    let vtxt = format!("{}", (sv * 100.0).round() as u32);
    ui.capsule_slider(a.cut_top(42.0), sv, volume_glyph(st), &vtxt, tr("Volume"), Slide::Volume);
}

fn draw_music_poster(ui: &mut Ui) {
    use lumo_platform::media::Cmd;
    let st = ui.st;
    let full = ui.p.area();
    let tint = music_color(st);
    let bg = tint.mix(rgb(0x141418), 0.25);
    let fg = ink_on(bg);
    ui.p.fill_gradient(full, 26.0, &[(0.0, bg), (1.0, bg.mix(Color::BLACK, 0.35))], false);

    let mut a = full.inset(20.0, 18.0);
    if draw_activity_switcher(ui, &mut a) {
        a.cut_top(10.0);
    }
    let mut head = a.cut_top(34.0);
    let back = head.cut_left(34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, fg.alpha(0.16));
    ui.p.icon(g::LEFT, back, 15.0, fg);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Home));
    let lyr = head.cut_right(34.0);
    ui.p.circle(lyr.cx(), lyr.cy(), 17.0, fg.alpha(0.16));
    ui.p.icon(g::LYRICS, lyr, 15.5, fg);
    ui.spot(lyr, tr("Lyrics"), 17.0, Act::ToggleLyrics).tip = Some(tr("Lyrics").into());
    a.cut_top(10.0);

    let Some(t) = &st.track else { return ui.empty(a, g::SPACE_MUSIC, tr("Nothing is playing"), ""); };
    let art = a.cut_top(176.0).center(176.0, 176.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, art, 20.0, 1.0),
        None => {
            ui.p.fill(art, 20.0, fg.alpha(0.14));
            ui.p.icon(g::SPACE_MUSIC, art, 54.0, fg);
        }
    }
    a.cut_top(16.0);
    ui.text(&t.title, a.cut_top(34.0), 25.0, 800, fg);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    ui.text(artist, a.cut_top(20.0), 14.0, 600, fg.alpha(0.75));
    a.cut_top(14.0);

    let now = t.now();
    let v = if t.duration > 0.0 { (now / t.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    draw_music_seek(ui, "music:poster:seek", a.cut_top(14.0), v, fg, fg.alpha(0.26), t.playing, t.can_seek, t.duration > 0.0);
    a.cut_top(16.0);

    let mut row = a.cut_top(54.0);
    let play_r = row.cut_left(54.0);
    ui.p.circle(play_r.cx(), play_r.cy(), 27.0, fg);
    ui.p.icon(if t.playing { g::PAUSE } else { g::PLAY }, play_r, 22.0, ink_on(fg));
    ui.spot(play_r, if t.playing { tr("Pause") } else { tr("Play") }, 27.0, Act::Media(Cmd::Toggle));
    row.cut_left(14.0);
    let prev = row.cut_left(42.0).center(40.0, 40.0);
    ui.p.circle(prev.cx(), prev.cy(), 20.0, fg.alpha(0.16));
    ui.p.icon(g::PREV, prev, 18.0, fg);
    if t.can_prev {
        ui.spot(prev, tr("Previous"), 20.0, Act::Media(Cmd::Prev));
    }
    row.cut_left(8.0);
    let next = row.cut_left(42.0).center(40.0, 40.0);
    ui.p.circle(next.cx(), next.cy(), 20.0, fg.alpha(0.16));
    ui.p.icon(g::NEXT, next, 18.0, fg);
    if t.can_next {
        ui.spot(next, tr("Next"), 20.0, Act::Media(Cmd::Next));
    }
}

fn draw_music_ink(ui: &mut Ui) {
    use lumo_platform::media::Cmd;
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(20.0, 18.0);
    if draw_activity_switcher(ui, &mut a) {
        a.cut_top(10.0);
    }
    let mut head = a.cut_top(34.0);
    a.cut_top(12.0);
    let back = head.cut_left(32.0).center(30.0, 30.0);
    ui.p.circle(back.cx(), back.cy(), 15.0, c.card);
    ui.p.icon(g::LEFT, back, 14.0, c.text);
    ui.spot(back, tr("Back"), 15.0, Act::Open(What::Home));
    head.cut_left(8.0);
    let lyr = head.cut_right(30.0).center(28.0, 28.0);
    ui.icon_button(lyr, g::LYRICS, tr("Lyrics"), Act::ToggleLyrics).tip = Some(tr("Lyrics").into());
    head.cut_right(6.0);
    ui.text(tr("Music"), head, 15.5, 600, c.dim);
    let Some(t) = &st.track else { return ui.empty(a, g::SPACE_MUSIC, tr("Nothing is playing"), ""); };

    let wave = a.cut_top(96.0);
    a.cut_top(14.0);
    let bars = 24usize;
    let gap = 5.0;
    let bw = ((wave.w - gap * (bars as f32 - 1.0)) / bars as f32).clamp(3.0, 6.0);
    let total_w = bars as f32 * bw + (bars as f32 - 1.0) * gap;
    let sx = wave.cx() - total_w / 2.0;
    for i in 0..bars {
        let lvl = st.levels.get(i % st.levels.len()).copied().unwrap_or(0.25);
        let env = 1.0 - ((i as f32 / (bars - 1) as f32) - 0.5).abs() * 1.3;
        let bh = (wave.h * (0.18 + lvl.max(0.22) * env.max(0.25))).clamp(10.0, wave.h - 6.0);
        ui.p.fill(rect(sx + i as f32 * (bw + gap), wave.cy() - bh / 2.0, bw, bh), bw / 2.0, if t.playing { c.accent } else { c.faint });
    }

    ui.center(&t.title, a.cut_top(26.0), 19.0, 400, c.text);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    ui.center(artist, a.cut_top(20.0), 12.5, 400, c.dim);
    a.cut_top(14.0);

    let now = t.now();
    let v = if t.duration > 0.0 { (now / t.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    draw_music_seek(ui, "music:ink:seek", a.cut_top(14.0), v, c.text, c.track, t.playing, t.can_seek, t.duration > 0.0);
    a.cut_top(16.0);
    transport_keys(
        ui,
        a.cut_top(42.0),
        t.playing,
        t.can_prev.then_some(Cmd::Prev),
        Some(Cmd::Toggle),
        t.can_next.then_some(Cmd::Next),
    );
}

fn draw_music_tinted(ui: &mut Ui) {
    use lumo_platform::media::Cmd;
    let (st, c) = (ui.st, ui.c);
    let tint = music_color(st);
    let mut a = ui.p.area().inset(16.0, 16.0);
    if draw_activity_switcher(ui, &mut a) {
        a.cut_top(10.0);
    }
    let mut head = a.cut_top(34.0);
    a.cut_top(10.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 15.0, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Home));
    head.cut_left(10.0);
    let lyr = head.cut_right(32.0).center(30.0, 30.0);
    ui.icon_button(lyr, g::LYRICS, tr("Lyrics"), Act::ToggleLyrics).tip = Some(tr("Lyrics").into());
    head.cut_right(6.0);
    ui.text(tr("Music"), head, 17.0, 700, c.text);
    let Some(t) = &st.track else { return ui.empty(a, g::SPACE_MUSIC, tr("Nothing is playing"), ""); };

    let c1 = a.cut_top(134.0);
    a.cut_top(10.0);
    ui.tinted_card(c1, c.card_radius, Some(tint));
    let mut r1 = c1.inset(14.0, 14.0);
    let mut top = r1.cut_top(68.0);
    let art = top.cut_left(68.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, art, 13.0, 1.0),
        None => {
            ui.p.fill(art, 13.0, tint.alpha(0.24));
            ui.p.icon(g::SPACE_MUSIC, art, 24.0, tint);
        }
    }
    top.cut_left(12.0);
    ui.text(&t.title, rect(top.x, top.y + 10.0, top.w, 22.0), 16.5, 700, c.text);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    ui.text(artist, rect(top.x, top.y + 34.0, top.w, 18.0), 12.5, 500, c.dim);
    r1.cut_top(12.0);
    let now = t.now();
    let v = if t.duration > 0.0 { (now / t.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    draw_music_seek(ui, "music:tinted:seek", r1.cut_top(14.0), v, c.accent, c.track, t.playing, t.can_seek, t.duration > 0.0);

    let c2 = a.cut_top(68.0);
    a.cut_top(10.0);
    ui.card(c2);
    transport_keys(
        ui,
        c2,
        t.playing,
        t.can_prev.then_some(Cmd::Prev),
        Some(Cmd::Toggle),
        t.can_next.then_some(Cmd::Next),
    );

    let c3 = a.cut_top(58.0);
    ui.card(c3);
    let sv = if st.sound.muted { 0.0 } else { st.sound.volume };
    let vtxt = format!("{}", (sv * 100.0).round() as u32);
    ui.capsule_slider(c3.inset(10.0, 8.0), sv, volume_glyph(st), &vtxt, tr("Volume"), Slide::Volume);
}

fn draw_music_vinyl(ui: &mut Ui) {
    use lumo_platform::media::Cmd;
    let (st, c) = (ui.st, ui.c);
    let tint = music_color(st);
    let mut a = ui.p.area().inset(16.0, 16.0);
    if draw_activity_switcher(ui, &mut a) {
        a.cut_top(10.0);
    }
    let Some(t) = &st.track else { return ui.empty(a, g::VINYL, tr("Nothing is playing"), ""); };

    let left = a.cut_left(172.0);
    a.cut_left(14.0);
    let disc_r = 56.0;
    let disc_cx = left.x + 114.0;
    let disc_cy = left.cy();
    ui.p.circle(disc_cx, disc_cy, disc_r, rgb(0x141418));
    ui.p.ring(disc_cx, disc_cy, disc_r - 6.0, 1.2, 1.0, Color::WHITE.alpha(0.10), Color::WHITE.alpha(0.10));
    ui.p.ring(disc_cx, disc_cy, disc_r - 16.0, 1.2, 1.0, Color::WHITE.alpha(0.08), Color::WHITE.alpha(0.08));
    ui.p.circle(disc_cx, disc_cy, 19.0, tint);
    ui.p.circle(disc_cx, disc_cy, 5.0, rgb(0x0b0b0e));
    let sleeve = rect(left.x, left.cy() - 62.0, 124.0, 124.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, sleeve, 12.0, 1.0),
        None => {
            ui.p.fill(sleeve, 12.0, c.card);
            ui.p.icon(g::VINYL, sleeve, 40.0, c.accent);
        }
    }
    ui.p.stroke(sleeve, 12.0, 1.0, c.line);

    let mut head = a.cut_top(28.0);
    let back = head.cut_right(28.0).center(26.0, 26.0);
    ui.p.circle(back.cx(), back.cy(), 13.0, c.card);
    ui.p.icon(g::LEFT, back, 13.0, c.text);
    ui.spot(back, tr("Back"), 13.0, Act::Open(What::Home));
    head.cut_right(6.0);
    let lyr = head.cut_right(28.0).center(26.0, 26.0);
    ui.icon_button(lyr, g::LYRICS, tr("Lyrics"), Act::ToggleLyrics).tip = Some(tr("Lyrics").into());
    ui.text(&t.title, a.cut_top(26.0), 17.5, 700, c.text);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    ui.text(artist, a.cut_top(20.0), 12.5, 500, c.dim);
    a.cut_top(12.0);
    let now = t.now();
    let v = if t.duration > 0.0 { (now / t.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    draw_music_seek(ui, "music:vinyl:seek", a.cut_top(14.0), v, c.accent, c.track, t.playing, t.can_seek, t.duration > 0.0);
    a.cut_top(14.0);
    transport_keys(
        ui,
        a.cut_top(38.0),
        t.playing,
        t.can_prev.then_some(Cmd::Prev),
        Some(Cmd::Toggle),
        t.can_next.then_some(Cmd::Next),
    );
}

fn draw_music_mini(ui: &mut Ui) {
    use lumo_platform::media::Cmd;
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(14.0, 12.0);
    if draw_activity_switcher(ui, &mut a) {
        a.cut_top(8.0);
    }
    let Some(t) = &st.track else { return ui.empty(a, g::SPACE_MUSIC, tr("Nothing is playing"), ""); };

    let now = t.now();
    let v = if t.duration > 0.0 { (now / t.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    draw_music_seek(ui, "music:mini:seek", a.cut_top(14.0), v, c.accent, c.track, t.playing, t.can_seek, t.duration > 0.0);
    a.cut_top(4.0);

    let mut row = a.cut_top(58.0);
    let art = row.cut_left(56.0).center(54.0, 54.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, art, 11.0, 1.0),
        None => {
            ui.p.fill(art, 11.0, c.card);
            ui.p.icon(g::SPACE_MUSIC, art, 22.0, c.accent);
        }
    }
    row.cut_left(12.0);
    let play_r = row.cut_right(44.0).center(42.0, 42.0);
    ui.p.circle(play_r.cx(), play_r.cy(), 21.0, c.accent);
    ui.p.icon(if t.playing { g::PAUSE } else { g::PLAY }, play_r, 18.0, c.on_accent);
    ui.spot(play_r, if t.playing { tr("Pause") } else { tr("Play") }, 21.0, Act::Media(Cmd::Toggle));
    row.cut_right(6.0);
    let next = row.cut_right(28.0).center(26.0, 26.0);
    ui.icon_button(next, g::NEXT, tr("Next"), Act::Media(Cmd::Next));
    let prev = row.cut_right(28.0).center(26.0, 26.0);
    ui.icon_button(prev, g::PREV, tr("Previous"), Act::Media(Cmd::Prev));
    row.cut_right(6.0);
    ui.text(&t.title, rect(row.x, row.y + 8.0, row.w, 22.0), 15.0, 700, c.text);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    ui.text(artist, rect(row.x, row.y + 30.0, row.w, 18.0), 12.0, 500, c.dim);

    a.cut_top(10.0);
    let mut foot = a.cut_top(30.0);
    let back = foot.cut_left(30.0).center(28.0, 28.0);
    ui.p.circle(back.cx(), back.cy(), 14.0, c.card);
    ui.p.icon(g::LEFT, back, 13.0, c.text);
    ui.spot(back, tr("Back"), 14.0, Act::Open(What::Home));
    foot.cut_left(6.0);
    let lyr = foot.cut_left(30.0).center(28.0, 28.0);
    ui.icon_button(lyr, g::LYRICS, tr("Lyrics"), Act::ToggleLyrics).tip = Some(tr("Lyrics").into());
    foot.cut_left(8.0);
    let sv = if st.sound.muted { 0.0 } else { st.sound.volume };
    ui.slider(foot, sv, Some(volume_glyph(st)), tr("Volume"), Slide::Volume);
}

/// Revamped Smooth Tools panel: Focus hero card, Clock/Calendar/Reminders tiles,
/// Notes & Habits cards, Calculator, Convert, Clipboard, File Shelf, Voice Mixer, Passwords & Accounts rows, and Spaces launcher card.
pub fn tools_size(_st: &State, ctx: Ctx) -> (f32, f32) {
    (412.0, 790.0f32.min(ctx.h - 24.0))
}

pub fn draw_tools(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(15.0, 15.0);
    ui.out.entrance = Some(Entrance::card(0));

    // Header: circular `<` back button + bold "Tools" (bounces cleanly on open).
    let mut head = a.cut_top(36.0);
    a.cut_top(10.0);
    let back = head.cut_left(34.0).center(34.0, 34.0);
    ui.p.circle(back.cx(), back.cy(), 17.0, c.card);
    ui.p.icon(g::LEFT, back, 16.5, c.text);
    ui.spot(back, tr("Back"), 17.0, Act::Open(What::Home));
    head.cut_left(10.0);
    ui.enter_heading("tools:hdr:title", tr("Tools"), head, 18.5, 700, c.text, Align::Left);

    // Row 1: Focus hero card (`25:00 ready` + large amber ring + active M3 wavy progress when running).
    let focus_card = a.cut_top(106.0);
    a.cut_top(10.0);
    ui.card(focus_card);
    let (frac, secs, status, focus_act, running_now) = match &st.timer {
        Some(t) => {
            let l = t.left().as_secs_f32();
            let f = (l / t.total.max(1) as f32).clamp(0.0, 1.0);
            let s = if t.paused.is_some() { tr("Paused") } else { tr("running") };
            (f, l.ceil() as i64, s, Act::TimerPause, t.paused.is_none())
        }
        None => (0.42, st.cfg.home.focus_minutes * 60, tr("ready"), Act::Focus, false),
    };
    let fs = ui.spot(focus_card, tr("Focus"), c.card_radius, focus_act);
    if st.timer.is_some() {
        fs.alt = Act::TimerStop;
    }
    let mut fc = focus_card.inset(18.0, 12.0);
    let ring = fc.cut_right(66.0);
    ui.p.ring(ring.cx(), ring.cy(), 27.0, 5.5, frac, c.warn, c.track);
    ui.text(tr("Focus"), rect(fc.x, fc.y + 1.0, fc.w, 18.0), 13.5, 600, c.dim);
    let time_s = countdown(secs);
    let tw = ui.p.measure(&time_s, 32.0, 800).ceil() + 10.0;
    ui.text(&time_s, rect(fc.x, fc.y + 20.0, tw.min(fc.w), 42.0), 32.0, 800, c.text);
    if fc.w > tw + 24.0 {
        ui.text(status, rect(fc.x + tw, fc.y + 38.0, fc.w - tw, 20.0), 13.5, 500, c.dim);
    }
    if st.timer.is_some() {
        let wave_r = rect(fc.x, fc.bottom() - 13.0, (fc.w - 10.0).max(40.0), 12.0);
        ui.wavy_progress("tools:focus:wave", wave_r, 1.0 - frac, c.warn, c.track, running_now);
    }

    // Row 2: 3 equal square tiles (Clock, Calendar, Reminders).
    let today = st.today();
    let cal_sub = format!("{} {}", weekday_short(today.weekday()).trim_end_matches('.'), today.d);
    let clock_sub = match &st.timer {
        Some(t) => countdown(t.left().as_secs_f32().ceil() as i64),
        None => tr("No alarm").to_string(),
    };
    let open_todos = st.todos.iter().filter(|t| !t.done).count();
    let rem_sub = if open_todos == 0 {
        tr("All clear").to_string()
    } else {
        tr("{} open").replace("{}", &open_todos.to_string())
    };

    let row3 = a.cut_top(96.0).columns(3, 9.0);
    a.cut_top(10.0);
    let tiles: [(char, Color, &str, &str, Act); 3] = [
        (g::ALARM, rgb(0xf59e0b), tr("Clock"), &clock_sub, Act::Open(What::Home)),
        (g::CALENDAR, rgb(0xf87171), tr("Calendar"), &cal_sub, Act::Open(What::Notifications)),
        (g::BELL, rgb(0x38bdf8), tr("Reminders"), &rem_sub, Act::Open(What::Home)),
    ];
    for (tile, (gl, col, title, sub, act)) in row3.into_iter().zip(tiles) {
        ui.card(tile);
        ui.spot(tile, title, c.card_radius, act);
        let t = tile.inset(13.0, 12.0);
        ui.p.icon(gl, rect(t.x, t.y, 24.0, 24.0), 21.0, col);
        ui.text(title, rect(t.x, t.bottom() - 37.0, t.w, 19.0), 13.8, 700, c.text);
        ui.text(sub, rect(t.x, t.bottom() - 18.0, t.w, 17.0), 12.0, 500, c.dim);
    }

    // Row 3: 2 large vertical cards — Notes (46%) and Habits (54%) so habit names + streak badges fit cleanly.
    let mid = a.cut_top(146.0);
    a.cut_top(10.0);
    let gap = 10.0;
    let notes_w = ((mid.w - gap) * 0.46).round();
    let notes_r = rect(mid.x, mid.y, notes_w, mid.h);
    let habits_r = rect(mid.x + notes_w + gap, mid.y, mid.w - notes_w - gap, mid.h);

    // Notes card.
    ui.card(notes_r);
    ui.spot(notes_r, tr("Notes"), c.card_radius, Act::Open(What::Notes));
    let mut nr = notes_r.inset(14.0, 14.0);
    ui.text(tr("Notes"), nr.cut_top(22.0), 15.0, 700, c.text);
    nr.cut_top(4.0);
    if let Some(note) = st.quick_notes.first() {
        let title = if note.title.trim().is_empty() { tr("Untitled") } else { note.title.trim() };
        ui.text(title, nr.cut_top(20.0), 13.0, 600, c.text);
        let preview = note.body.trim().replace('\n', " ");
        if !preview.is_empty() {
            ui.para(&preview, nr, 12.2, c.dim);
        }
    } else {
        ui.para(tr("Write something down"), nr, 12.8, c.dim);
    }

    // Habits card (full-card hover FIRST, nested habit checkboxes SECOND!).
    ui.card(habits_r);
    ui.spot(habits_r, tr("Habits"), c.card_radius, Act::Open(What::Habits));
    let mut hr = habits_r.inset(12.0, 14.0);
    let h_head = hr.cut_top(22.0);
    ui.text(tr("Habits"), h_head, 15.0, 700, c.text);
    hr.cut_top(4.0);
    if st.habits.is_empty() {
        ui.para(tr("Start a streak"), hr, 12.8, c.dim);
    } else {
        for habit in st.habits.iter().take(3) {
            let mut row = hr.cut_top(28.0);
            if row.h < 22.0 {
                break;
            }
            let done = habit.done_on(today);
            let streak = habit.streak(today);
            let cb = row.cut_left(18.0).center(16.0, 16.0);
            ui.out.sprites.push(Sprite {
                key: format!("tools:habit:{}", habit.id),
                r: cb,
                draw: Drawn::CheckDot { checked: done, bg: if done { c.good } else { c.faint }, fg: ink_on(c.good) },
                magnify: false,
                delay_ms: 0,
            });
            row.cut_left(5.0);
            if streak > 0 {
                let s_txt = format!("{streak}");
                let sw = ui.p.measure(&s_txt, 11.0, 700).ceil() + 14.0;
                let mut sr = row.cut_right(sw);
                ui.p.icon(g::FLAME, sr.cut_left(12.0), 12.0, c.warn);
                ui.text(&s_txt, sr, 11.0, 700, c.warn);
                row.cut_right(4.0);
            }
            ui.text(&habit.name, row, 11.8, 600, if done { c.dim } else { c.text });
            ui.spot(rect(cb.x - 2.0, row.y, habits_r.right() - cb.x - 10.0, row.h), &habit.name, 8.0, Act::HabitToggle(habit.id)).role = Role::Toggle(done);
        }
    }

    // Row 4: 2 clean quick rows opening built-in Calculator (`What::Calc`) & Unit Converter (`What::Convert`).
    let calc_row = a.cut_top(44.0);
    let calc_hint = if !st.calc_result.is_empty() {
        format!("{} = {}", st.calc_expr, st.calc_result)
    } else {
        tr("5 × 6, then Enter").to_string()
    };
    {
        ui.spot(calc_row, tr("Calculator"), 12.0, Act::Open(What::Calc));
        let mut r = calc_row.inset(8.0, 0.0);
        ui.p.icon(g::CALC, r.cut_left(22.0), 18.0, c.dim);
        r.cut_left(8.0);
        let cw = ui.p.measure(tr("Calculator"), 14.2, 700) + 10.0;
        ui.text(tr("Calculator"), r.cut_left(cw), 14.2, 700, c.text);
        ui.right(&calc_hint, r, 13.0, 500, c.dim);
    }
    ui.p.fill(rect(a.x + 8.0, a.y, a.w - 16.0, 1.0), 0.0, c.line);
    a.cut_top(1.0);

    let conv_row = a.cut_top(44.0);
    let conv_sample = match st.convert_preset.kind % 3 {
        0 => "1 km = 0.621371 mi",
        1 => "1 kg = 2.20462 lb",
        _ => "20 °C = 68 °F",
    };
    let conv_shown = lumo_core::convert::eval_with_preset(st.draft(Field::Convert), st.convert_preset)
        .map(|res| res.equation())
        .unwrap_or_else(|| conv_sample.to_string());
    {
        let s = ui.spot(conv_row, tr("Convert"), 12.0, Act::Open(What::Convert));
        s.alt = Act::ConvertCopy;
        let mut r = conv_row.inset(8.0, 0.0);
        ui.p.icon(g::CONVERT, r.cut_left(22.0), 18.0, c.dim);
        r.cut_left(8.0);
        let cw = ui.p.measure(tr("Convert"), 14.2, 700) + 10.0;
        ui.text(tr("Convert"), r.cut_left(cw), 14.2, 700, c.text);
        ui.right(&conv_shown, r, 13.0, 500, c.dim);
    }
    ui.p.fill(rect(a.x + 8.0, a.y, a.w - 16.0, 1.0), 0.0, c.line);
    a.cut_top(1.0);

    let clip_row = a.cut_top(43.0);
    let clip_count = st.stash.items.len();
    let clip_hint = if clip_count == 0 {
        tr("History & stash").to_string()
    } else {
        lumo_core::i18n::plural(clip_count as u64, "item", "items")
    };
    {
        ui.spot(clip_row, tr("Clipboard"), 12.0, Act::Open(What::Clips));
        let mut r = clip_row.inset(8.0, 0.0);
        ui.p.icon(g::CLIPBOARD, r.cut_left(22.0), 18.0, c.dim);
        r.cut_left(8.0);
        let cw = ui.p.measure(tr("Clipboard"), 14.2, 700) + 10.0;
        ui.text(tr("Clipboard"), r.cut_left(cw), 14.2, 700, c.text);
        ui.right(&clip_hint, r, 13.0, 500, c.dim);
    }
    ui.p.fill(rect(a.x + 8.0, a.y, a.w - 16.0, 1.0), 0.0, c.line);
    a.cut_top(1.0);

    let shelf_row = a.cut_top(43.0);
    let shelf_count = st.shelf.len();
    let shelf_hint = if shelf_count == 0 {
        tr("Drop files here").to_string()
    } else {
        lumo_core::i18n::plural(shelf_count as u64, "file", "files")
    };
    {
        ui.spot(shelf_row, tr("File Shelf"), 12.0, Act::OpenShelf);
        let mut r = shelf_row.inset(8.0, 0.0);
        ui.p.icon(g::SHELF, r.cut_left(22.0), 18.0, if shelf_count > 0 { c.accent } else { c.dim });
        r.cut_left(8.0);
        let sw = ui.p.measure(tr("File Shelf"), 14.2, 700) + 10.0;
        ui.text(tr("File Shelf"), r.cut_left(sw), 14.2, 700, c.text);
        ui.right(&shelf_hint, r, 13.0, 500, if shelf_count > 0 { c.accent } else { c.dim });
    }
    ui.p.fill(rect(a.x + 8.0, a.y, a.w - 16.0, 1.0), 0.0, c.line);
    a.cut_top(1.0);

    let voice_row = a.cut_top(43.0);
    let voice_on = st.cfg.voice.enabled;
    let voice_hint = if voice_on {
        let preset_name = st
            .cfg
            .voice
            .presets
            .iter()
            .find(|p| p.id == st.cfg.voice.active_preset)
            .map_or(tr("Live"), |p| p.name.as_str());
        format!("{} · {preset_name}", tr("Live"))
    } else {
        tr("Off").to_string()
    };
    {
        ui.spot(voice_row, tr("Voice Mixer"), 12.0, Act::OpenVoice);
        let mut r = voice_row.inset(8.0, 0.0);
        ui.p.icon(g::VOICE_MIXER, r.cut_left(22.0), 18.0, if voice_on { c.good } else { c.dim });
        r.cut_left(8.0);
        let vw = ui.p.measure(tr("Voice Mixer"), 14.2, 700) + 10.0;
        ui.text(tr("Voice Mixer"), r.cut_left(vw), 14.2, 700, c.text);
        ui.right(&super::ai::fit_line(ui, &voice_hint, r.w, 12.6, 600), r, 12.6, 600, if voice_on { c.good } else { c.dim });
    }
    a.cut_top(8.0);

    // Compact 2-column quick action pills: Passwords (`What::Vault`) & Accounts (`What::Accounts`).
    let pair = a.cut_top(40.0).columns(2, 8.0);
    let vault_hint = if st.vault.unlocked {
        tr("Unlocked")
    } else if !st.cfg.vault.accounts.is_empty() {
        tr("Locked")
    } else {
        tr("Vault")
    };
    {
        ui.card(pair[0]);
        ui.spot(pair[0], tr("Passwords"), 12.0, Act::OpenVault);
        let mut r = pair[0].inset(12.0, 0.0);
        ui.p.icon(g::KEY_ICON, r.cut_left(18.0), 16.5, c.accent);
        r.cut_left(7.0);
        let pw_w = ui.p.measure(tr("Passwords"), 13.0, 700).ceil() + 4.0;
        ui.text(tr("Passwords"), r.cut_left(pw_w.min(r.w)), 13.0, 700, c.text);
        if r.w >= 34.0 {
            ui.right(vault_hint, r, 11.2, 500, c.dim);
        }
    }
    {
        ui.card(pair[1]);
        ui.spot(pair[1], tr("Accounts"), 12.0, Act::OpenAccounts(AccountsTab::Ai));
        let mut r = pair[1].inset(12.0, 0.0);
        ui.p.icon(g::USER_PLUS, r.cut_left(18.0), 16.5, c.accent);
        r.cut_left(7.0);
        let ac_w = ui.p.measure(tr("Accounts"), 13.0, 700).ceil() + 4.0;
        ui.text(tr("Accounts"), r.cut_left(ac_w.min(r.w)), 13.0, 700, c.text);
        let total_accts = st.cfg.ai.connections.len() + st.cfg.vault.accounts.len() + st.mail_accounts().len();
        if total_accts > 0 && r.w >= 24.0 {
            ui.right(&total_accts.to_string(), r, 11.5, 700, c.dim);
        }
    }
    a.cut_top(10.0);

    // Row 5: Bottom Spaces launcher card (`Several apps in one go >`).
    let spaces_card = a.cut_top(64.0);
    ui.card(spaces_card);
    ui.spot(spaces_card, tr("Spaces"), c.card_radius, Act::Open(What::Spaces));
    let mut sc = spaces_card.inset(16.0, 0.0);
    ui.p.icon(g::SPACES, sc.cut_left(26.0), 22.0, c.text);
    sc.cut_left(12.0);
    ui.p.icon(g::RIGHT, sc.cut_right(16.0), 15.5, c.dim);
    ui.text(tr("Spaces"), rect(sc.x, sc.y + 11.0, sc.w, 21.0), 14.8, 700, c.text);
    ui.text(tr("Several apps in one go"), rect(sc.x, sc.y + 33.0, sc.w, 18.0), 12.5, 500, c.dim);
}

/// Compact Smooth Quick Notes scratchpad, saved locally in `notes.json`.
pub fn notes_size(ctx: Ctx) -> (f32, f32) {
    (524.0f32.min(ctx.w - 24.0), 404.0f32.min(ctx.h - 24.0))
}

pub fn draw_notes(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(16.0, 14.0);

    ui.out.entrance = Some(Entrance::card(0));
    // Header: < Notes + Yellow/Accent New button + Copy + Delete.
    let mut head = a.cut_top(34.0);
    a.cut_top(10.0);
    ui.icon_button(head.cut_left(30.0).center(28.0, 28.0), g::BACK, tr("Back"), Act::Open(What::Tools));
    head.cut_left(6.0);
    let add_r = head.cut_right(30.0).center(28.0, 28.0);
    ui.p.circle(add_r.cx(), add_r.cy(), 14.0, c.warn);
    ui.p.icon(g::ADD, add_r, 13.0, ink_on(c.warn));
    ui.spot(add_r, tr("New note"), 14.0, Act::NoteNew).tip = Some(tr("New note").into());
    if let Some(id) = st.active_note {
        head.cut_right(6.0);
        ui.icon_button(head.cut_right(28.0).center(26.0, 26.0), g::DELETE, tr("Delete"), Act::NoteRemove(id));
        head.cut_right(4.0);
        ui.icon_button(head.cut_right(28.0).center(26.0, 26.0), g::COPY, tr("Copy"), Act::NoteCopy(id));
    }
    ui.enter_heading("notes:hdr:title", tr("Notes"), head, 16.5, 700, c.text, Align::Left);

    // Left scrollable list of notes + right editor pane.
    let left = a.cut_left(174.0);
    a.cut_left(12.0);
    ui.p.fill(rect(a.x - 6.0, a.y, 1.0, a.h), 0.5, c.line);

    if st.quick_notes.is_empty() {
        ui.empty(left, g::EDIT, tr("No notes yet"), tr("Click + to start one"));
    } else {
        ui.out.body = Some((left, st.quick_notes.len() as f32 * 52.0 + 4.0));
    }

    // Right editor card: Title, wrapped multi-line note preview, and live editor input.
    ui.card(a);
    let mut ed = a.inset(12.0, 12.0);
    let title_r = ed.cut_top(34.0);
    ui.field(title_r, Field::NoteTitle, tr("Title"), None, 15.0);
    ed.cut_top(8.0);
    let foot = ed.cut_bottom(18.0);
    ed.cut_bottom(6.0);
    let input_r = ed.cut_bottom(34.0);
    ed.cut_bottom(8.0);

    // Top-aligned wrapped note content area (clicking focuses the editor input).
    ui.p.fill(ed, 12.0, c.well);
    let body_text = st.draft(Field::NoteBody);
    let text_box = ed.inset(12.0, 10.0);
    if body_text.trim().is_empty() {
        ui.para(tr("Write something down…"), text_box, 13.0, c.faint);
    } else {
        ui.para(body_text, text_box, 13.0, c.text);
    }
    ui.spot(ed, tr("Edit note"), 12.0, Act::Field(Field::NoteBody)).glow = None;
    ui.field(input_r, Field::NoteBody, tr("Type note text (Enter = new line)…"), Some(g::EDIT), 12.5);

    let chars = body_text.chars().count();
    let status = if chars == 0 {
        tr("Enter = new line · Saved locally").to_string()
    } else {
        format!("{} · {}", lumo_core::i18n::plural(chars as u64, "character", "characters"), tr("Enter = new line · Saved locally"))
    };
    ui.text(&status, foot, 11.0, 400, c.faint);
}

pub fn notes_body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    for note in &st.quick_notes {
        let row = a.cut_top(52.0).inset(0.0, 2.0);
        let on = st.active_note == Some(note.id);
        ui.p.fill(row, 11.0, if on { c.raised } else { c.card });
        if on {
            ui.p.fill(rect(row.x + 4.0, row.y + 10.0, 3.0, row.h - 20.0), 1.5, c.warn);
        }
        let title = if note.title.trim().is_empty() { tr("Untitled") } else { note.title.trim() };
        let preview = note.body.trim().replace('\n', " · ");
        let preview = if preview.is_empty() { tr("Empty note") } else { &preview };
        let inner = row.inset(12.0, 6.0);
        ui.text(title, rect(inner.x, inner.y, inner.w, 18.0), 12.5, 600, c.text);
        ui.text(preview, rect(inner.x, inner.y + 18.0, inner.w, 16.0), 11.0, 400, c.dim);
        ui.spot(row, title, 11.0, Act::NoteSelect(note.id)).role = Role::Radio(on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_music_tools_and_notes_fit_common_monitors() {
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let st = State::new(Default::default(), look);
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (1080.0, 1920.0)] {
            let ctx = Ctx { apps: 10, monitor: 1, w, h };
            for s in [size(&st, ctx), music_size(&st, ctx), tools_size(&st, ctx), notes_size(ctx)] {
                assert!(s.0 <= w && s.1 <= h - 24.0, "{s:?} on {w}x{h}");
            }
        }
    }

    #[test]
    fn notes_sidebar_scrolls_beyond_six_notes() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        for id in 1..=15 {
            st.quick_notes.push(lumo_core::store::QuickNote { id, title: format!("Note {id}"), body: format!("Line 1\nLine 2 for {id}"), updated: id as i64 });
        }
        st.active_note = Some(1);
        let ctx = Ctx { apps: 6, monitor: 0, w: 1920.0, h: 1080.0 };
        let (w, h) = notes_size(ctx);
        let gfx = lumo_compose::Gfx::new().unwrap();
        let mut body_decl = None;
        let mut body_spots = 0;
        gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, w, h), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw_notes(&mut ui);
                body_decl = ui.out.body;
            });
            if let Some((area, total)) = body_decl {
                p.inner(rect(area.x, area.y, area.w, total), |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    notes_body(&mut ui);
                    body_spots = ui.out.spots.len();
                });
            }
        })
        .unwrap();
        let (_, total) = body_decl.expect("notes sidebar declares scrollable body");
        assert!(total >= 15.0 * 52.0);
        assert_eq!(body_spots, 15, "all 15 notes are clickable in the scrollable sidebar");
    }
}
