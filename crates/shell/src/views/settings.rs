//! Flagship Personalize Settings suite: grouped sidebar (`Page::PERSONALIZE_GROUPS`), live
//! `Find a setting` filter, live preview banner + 8 unified flagship Themes (`Look`), 15-panel
//! visual style picker (`Panels`), 7 visual Music player cards (`Music`), 6 procedural Wallpapers
//! (`Wallpaper`), plus clean `General`, `Bar`, `Notifications`, `Windows`, `Everyday`, `Shortcuts`,
//! `Gaming`, `Privacy`, and `About` pages (100% Smooth branding).
use super::bar::{degrees, greeting, music_color, net_glyph, sky_glyph, volume_glyph};
use super::welcome::mark;
use crate::state::*;
use crate::ui::*;
use lumo_compose::Align;
use lumo_core::color::{rgb, Color, Pack};
use lumo_core::config::*;
use lumo_core::date::{countdown, minutes, Date};
use lumo_core::i18n::{capital, long_date, tr, weekday_short};
use lumo_core::release::Version;
use lumo_core::{rect, Rect};
use std::rc::Rc;

pub const W: f32 = 940.0;
pub const H: f32 = 644.0;
pub const NAV: f32 = 224.0;
const NAV_ROW_H: f32 = 35.0;
const ROW_PAD: f32 = 16.0;
const ROW_RADIUS: f32 = 15.0;

/// Maximum vertical scroll offset for the left Personalize navigation rail at panel height `panel_h`.
pub fn nav_max_scroll(panel_h: f32) -> f32 {
    let nav_h = (panel_h - 28.0 - 40.0 - 4.0).max(0.0);
    let groups = Page::PERSONALIZE_GROUPS.iter().filter(|(t, _)| !t.is_empty()).count() as f32;
    let total_pages: usize = Page::PERSONALIZE_GROUPS.iter().map(|(_, ps)| ps.len()).sum();
    let total_nav_h = groups * 28.0 + total_pages as f32 * NAV_ROW_H + 6.0;
    (total_nav_h - nav_h).max(0.0)
}

fn page(p: Page) -> (char, &'static str, &'static str) {
    match p {
        Page::General => (g::SETTINGS, tr("General"), tr("Turn off whatever you do not like. The rest keeps working.")),
        Page::Look => (g::BRUSH, tr("Look"), tr("Color, opacity, and the shape of every panel at once.")),
        Page::Panels => (g::TILE, tr("Panels"), tr("Give each panel its own shape, and its own size.")),
        Page::Bar => (g::APPS, tr("Bar"), tr("Position, auto-hide, islands, and taskbar layout.")),
        Page::Wallpaper => (g::PICTURE, tr("Wallpaper"), tr("Painted by your PC, at the size of your screen.")),
        Page::Cursors => (g::CURSOR_PTR, tr("Cursors"), tr("Animated cursor packs and visibility recovery.")),
        Page::Music => (g::SPACE_MUSIC, tr("Music"), tr("In the bar, and in its own player.")),
        Page::Home => (g::HOME, tr("Home panel"), tr("Choose which widgets appear in Your Day.")),
        Page::Search => (g::SEARCH, tr("Start and search"), tr("Search engine, local files, and Start behavior.")),
        Page::Alerts => (g::BELL, tr("Notifications"), tr("Placement, duration, login codes, and live calls.")),
        Page::Capture => (g::SNIP, "Capture", "Screenshots, quick editor, and smooth screen recording."),
        Page::Windows => (g::TASK_VIEW, tr("Windows"), tr("Alt+Tab switcher, Spaces, and side-by-side tiling.")),
        Page::Everyday => (g::ZAP, tr("Everyday"), tr("Weather, calendars, Home widgets, AI limits, and Search.")),
        Page::Keys => (g::KEYBOARD, tr("Shortcuts"), tr("System hotkeys and keyboard navigation.")),
        Page::Gaming => (g::GAME, tr("Gaming"), tr("Step aside cleanly for full-screen games and parties.")),
        Page::Ai => (g::SPARKLE, tr("AI limits"), tr("Track Antigravity, Claude, Codex, and T3 Code usage limits.")),
        Page::Feeds => (g::GLOBE, tr("Weather and accounts"), tr("Location, calendars, and GitHub feed.")),
        Page::Privacy => (g::LOCK, tr("Privacy"), tr("Local-only storage and network transparency.")),
        Page::About => (g::INFO, tr("About"), tr("Version, updates, and license details.")),
    }
}

pub fn draw(ui: &mut Ui, p: Page) {
    let c = ui.c;
    let mut a = ui.p.area();
    ui.out.entrance = Some(Entrance::card(0));

    // Deeper grouped left navigation rail (`Personalize`) with smooth scroll + sliding active bar.
    let rail = a.cut_left(NAV);
    let rail_bg = if c.dark { c.solid.mix(Color::BLACK, 0.25) } else { c.well };
    ui.p.clip(rail);
    ui.p.fill(rect(rail.x, rail.y, rail.w + c.panel_radius, rail.h), c.panel_radius, rail_bg);
    ui.p.unclip();
    ui.p.fill(rect(rail.right() - 1.0, rail.y, 1.0, rail.h), 0.0, c.line);

    let mut nav = rail.inset(14.0, 14.0);
    let mut top = nav.cut_top(40.0);
    top.cut_left(6.0);
    mark(ui, top.cut_left(22.0).center(20.0, 20.0));
    top.cut_left(10.0);
    ui.text(tr("Personalize"), top, 17.5, 800, c.text);
    nav.cut_top(4.0);

    let row_h = NAV_ROW_H;
    let groups = Page::PERSONALIZE_GROUPS.iter().filter(|(t, _)| !t.is_empty()).count() as f32;
    let total_pages: usize = Page::PERSONALIZE_GROUPS.iter().map(|(_, ps)| ps.len()).sum();
    let total_nav_h = groups * 28.0 + total_pages as f32 * row_h + 6.0;
    let max_scroll = nav_max_scroll(rail.h);
    let scroll = ui.st.settings_tab_scroll.clamp(0.0, max_scroll);
    ui.p.clip(nav);
    let mut y = nav.y - scroll;
    let searching_settings = !ui.st.draft(Field::SettingsSearch).trim().is_empty();
    let active_nav_page = match p {
        Page::Home | Page::Search | Page::Ai | Page::Feeds => Page::Everyday,
        other => other,
    };
    for (group_title, pages) in Page::PERSONALIZE_GROUPS {
        if !group_title.is_empty() {
            y += 8.0;
            let gr = rect(nav.x + 10.0, y, nav.w - 20.0, 18.0);
            if gr.bottom() > nav.y && gr.y < nav.bottom() {
                ui.text(tr(group_title), gr, 10.5, 700, c.faint);
            }
            y += 20.0;
        }
        for &x in *pages {
            let r = rect(nav.x, y, nav.w - if max_scroll > 0.0 { 6.0 } else { 0.0 }, row_h).inset(0.0, 1.5);
            y += row_h;
            if r.bottom() <= nav.y || r.y >= nav.bottom() {
                continue;
            }
            let on = x == active_nav_page && !searching_settings;
            let (gl, name, _) = page(x);
            if on {
                ui.p.fill(r, 11.0, c.raised);
                let pill_top = (r.cy() - 9.0).max(nav.y);
                let pill_bot = (r.cy() + 9.0).min(nav.bottom());
                if pill_bot - pill_top >= 4.0 {
                    let pill = rect(r.x + 3.0, pill_top, 3.0, pill_bot - pill_top);
                    ui.out.sprites.push(Sprite {
                        key: "settings:nav:active".into(),
                        r: pill,
                        draw: Drawn::Dot(c.accent),
                        magnify: false,
                        delay_ms: 0,
                    });
                }
            }
            let hit_y = r.y.max(nav.y);
            let hit_b = r.bottom().min(nav.bottom());
            if hit_b > hit_y + 4.0 {
                ui.spot(rect(r.x, hit_y, r.w, hit_b - hit_y), name, 11.0, Act::Open(What::Settings(x))).role = Role::Radio(on);
            }
            let mut q = r.inset(12.0, 0.0);
            ui.p.icon(gl, q.cut_left(20.0), 17.5, if on { c.accent } else { c.dim });
            q.cut_left(10.0);
            ui.text(name, q, 13.0, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
            if x == Page::About && ui.st.update.newer().is_some() {
                ui.p.circle(r.right() - 14.0, r.cy(), 3.5, c.accent);
            }
        }
    }
    ui.p.unclip();
    if max_scroll > 0.0 {
        let thumb_h = (nav.h * nav.h / total_nav_h).clamp(24.0, nav.h);
        let thumb_y = nav.y + (nav.h - thumb_h) * (scroll / max_scroll);
        ui.p.fill(rect(nav.right() - 3.0, thumb_y, 3.0, thumb_h), 1.5, c.faint.alpha(0.5));
    }

    // Spacious right pane with page title, subtitle, live "Find a setting" pill, and circular X button.
    let mut a = a.inset(28.0, 20.0);
    let mut head = a.cut_top(54.0);
    let close_r = head.cut_right(36.0).center(34.0, 34.0);
    ui.p.circle(close_r.cx(), close_r.cy(), 17.0, c.card);
    ui.p.icon(g::CLOSE, close_r, 16.0, c.text);
    ui.spot(close_r, tr("Close"), 17.0, Act::Close);
    head.cut_right(10.0);

    let search_r = head.cut_right(212.0).center(212.0, 36.0);
    ui.field(search_r, Field::SettingsSearch, tr("Find a setting"), Some(g::SEARCH), 13.0);
    head.cut_right(12.0);

    let q_str = ui.st.draft(Field::SettingsSearch).trim().to_lowercase();
    let (_, title, sub) = page(p);
    if q_str.is_empty() {
        ui.enter_heading("settings:hdr:title", title, rect(head.x, head.y + 2.0, head.w, 28.0), 22.0, 800, c.text, Align::Left);
        ui.enter_text_line("settings:hdr:sub", sub, rect(head.x, head.y + 32.0, head.w, 18.0), 12.5, 500, c.dim, Align::Left, 1);
    } else {
        ui.text(tr("Search results"), rect(head.x, head.y + 2.0, head.w, 28.0), 22.0, 800, c.text);
        ui.text(
            &tr("Showing settings matching “{}”").replace("{}", ui.st.draft(Field::SettingsSearch).trim()),
            rect(head.x, head.y + 32.0, head.w, 18.0),
            12.5,
            500,
            c.dim,
        );
    }
    a.cut_top(12.0);

    // Pin the LIVE desktop / bar preview right above the scroll region on `Look` and `Bar`
    // so dragging sliders (Bar height, Island gap, Icon size, Tint) or toggling islands/edge/theme
    // transforms the live Smooth illustration smoothly right before your eyes without scrolling out of view!
    if q_str.is_empty() && matches!(p, Page::Look | Page::Bar) {
        let banner_h = if p == Page::Look { 184.0 } else { 146.0 };
        let banner = a.cut_top(banner_h);
        draw_live_desktop_preview(ui, banner, p == Page::Look);
        a.cut_top(10.0);
    }

    let h = {
        let mut l = List { ui, a: rect(0.0, 0.0, a.w, 1e5), dry: true, query: q_str };
        render_list(&mut l, p);
        1e5 - l.a.h
    };
    ui.out.body = Some((a, h + 16.0));
}

pub fn body(ui: &mut Ui, p: Page) {
    let a = ui.p.area();
    let query = ui.st.draft(Field::SettingsSearch).trim().to_lowercase();
    let mut l = List { ui, a, dry: false, query };
    render_list(&mut l, p);
}

fn render_list(l: &mut List, p: Page) {
    if l.query.is_empty() {
        rows(l, p);
    } else {
        for (_, pages) in Page::PERSONALIZE_GROUPS {
            for &x in *pages {
                rows(l, x);
            }
        }
    }
}

struct List<'u, 'a, 'p> {
    ui: &'u mut Ui<'a, 'p>,
    a: Rect,
    dry: bool,
    query: String,
}

type Pick<'x> = (&'x str, bool, Change);

impl List<'_, '_, '_> {
    fn matches(&self, title: &str, sub: &str) -> bool {
        self.query.is_empty() || title.to_lowercase().contains(&self.query) || sub.to_lowercase().contains(&self.query)
    }
    fn section(&mut self, s: &str) {
        if !self.query.is_empty() {
            return;
        }
        self.a.cut_top(10.0);
        let r = self.a.cut_top(26.0);
        if !self.dry {
            self.ui.text(&s.to_uppercase(), r.inset(4.0, 0.0), 11.0, 700, self.ui.c.faint);
        }
    }
    fn row(&mut self, title: &str, sub: &str, ctl: f32) -> Option<Rect> {
        self.card(title, sub, ctl).map(|r| r.inset(ROW_PAD, 0.0))
    }
    fn card(&mut self, title: &str, sub: &str, ctl: f32) -> Option<Rect> {
        if !self.matches(title, sub) {
            return None;
        }
        let text_w = (self.a.w - 2.0 * ROW_PAD - ctl - 14.0).max(80.0);
        let wrap_sub = !sub.is_empty() && self.ui.p.measure(sub, 12.0, 500) > text_w - 2.0;
        let row_h = if sub.is_empty() {
            54.0
        } else if wrap_sub {
            82.0
        } else {
            66.0
        };
        let r = self.a.cut_top(row_h).inset(0.0, 3.5);
        if self.dry {
            return None;
        }
        let c = self.ui.c;
        let rad = c.card_radius.min(ROW_RADIUS + 3.0);
        self.ui.p.fill(r, rad, c.card);
        if c.pack == lumo_core::color::Pack::Ink {
            self.ui.p.stroke(r, rad, 1.0, c.line);
        }
        let q = r.inset(ROW_PAD, 0.0);
        let w = q.w - ctl - 14.0;
        if sub.is_empty() {
            self.ui.text(title, rect(q.x, q.y, w, q.h), 14.0, 600, c.text);
        } else if wrap_sub {
            self.ui.text(title, rect(q.x, q.y + 10.0, w, 20.0), 14.0, 600, c.text);
            self.ui.para(sub, rect(q.x, q.y + 31.0, w, 36.0), 12.0, c.dim);
        } else {
            self.ui.text(title, rect(q.x, q.y + 10.0, w, 20.0), 14.0, 600, c.text);
            self.ui.text(sub, rect(q.x, q.y + 31.0, w, 18.0), 12.0, 500, c.dim);
        }
        Some(r)
    }
    fn toggle(&mut self, title: &str, sub: &str, on: bool, f: fn(&mut Config)) {
        self.switch(title, sub, on, Act::Set(Rc::new(f)));
    }
    fn switch(&mut self, title: &str, sub: &str, on: bool, act: Act) {
        if let Some(r) = self.card(title, sub, 50.0) {
            self.ui.toggle(r, ROW_PAD, ROW_RADIUS, on, title, act);
        }
    }
    fn pick(&mut self, title: &str, sub: &str, items: &[Pick]) {
        self.choose(title, sub, &items.iter().map(|(l, on, f)| (l.to_string(), *on, Act::Set(f.clone()))).collect::<Vec<_>>());
    }
    fn choose(&mut self, title: &str, sub: &str, items: &[(String, bool, Act)]) {
        let q_w = self.a.w - 2.0 * ROW_PAD;
        let cell_w = items.iter().map(|i| self.ui.p.measure(&i.0, 12.5, 700)).fold(0.0, f32::max) + 22.0;
        let w = (cell_w * items.len() as f32).min(q_w * 0.74);
        let text_w = self.ui.p.measure(title, 14.0, 600).max(if sub.is_empty() { 0.0 } else { self.ui.p.measure(sub, 12.0, 500) });
        if w + text_w + 18.0 > q_w {
            if !self.matches(title, sub) {
                return;
            }
            let r = self.a.cut_top(if sub.is_empty() { 86.0 } else { 104.0 }).inset(0.0, 3.5);
            if self.dry {
                return;
            }
            let c = self.ui.c;
            let rad = c.card_radius.min(ROW_RADIUS + 3.0);
            self.ui.p.fill(r, rad, c.card);
            if c.pack == lumo_core::color::Pack::Ink {
                self.ui.p.stroke(r, rad, 1.0, c.line);
            }
            let mut q = r.inset(ROW_PAD, 10.0);
            self.ui.text(title, q.cut_top(20.0), 14.0, 600, c.text);
            if !sub.is_empty() {
                q.cut_top(2.0);
                self.ui.text(sub, q.cut_top(18.0), 12.0, 500, c.dim);
            }
            let seg = q.cut_bottom(36.0);
            let from = self.ui.out.spots.len();
            self.ui.segments(seg, items);
            self.ui.out.spots[from..].iter_mut().for_each(|s| s.detail = title.into());
            return;
        }
        let Some(q) = self.row(title, sub, w) else { return };
        let r = rect(q.right() - w, q.cy() - 18.0, w, 36.0);
        let from = self.ui.out.spots.len();
        self.ui.segments(r, items);
        self.ui.out.spots[from..].iter_mut().for_each(|s| s.detail = title.into());
    }
    fn select(&mut self, title: &str, sub: &str, label: &str, widest: f32, menu: Menu) {
        let w = (widest + 62.0).min((self.a.w - 2.0 * ROW_PAD) * 0.5);
        let Some(q) = self.row(title, sub, w) else { return };
        let r = rect(q.right() - w, q.cy() - 17.0, w, 34.0);
        let c = self.ui.c;
        let rad = (r.h / 2.0).min(c.control_radius);
        self.ui.p.fill(r, rad, c.track);
        self.ui.text(label, rect(r.x + 14.0, r.y, (r.w - 38.0).max(20.0), r.h), 13.0, 600, c.text);
        self.ui.p.icon(g::DOWN, rect(r.right() - 26.0, r.y, 18.0, r.h), 13.0, c.dim);
        self.ui.spot(r, label, rad, Act::Open(What::Menu(menu))).detail = title.into();
    }
    fn button(&mut self, title: &str, sub: &str, label: &str, act: Act) {
        let w = self.ui.p.measure(label, 13.0, 700) + 34.0;
        if let Some(q) = self.row(title, sub, w) {
            self.ui.button(rect(q.right() - w, q.cy() - 17.0, w, 34.0), None, label, Kind::Normal, act).detail =
                [title, sub].iter().filter(|s| !s.is_empty()).map(|s| s.to_string()).collect::<Vec<_>>().join(", ");
        }
    }
    fn field(&mut self, title: &str, sub: &str, f: Field, hint: &str) {
        let w = (self.a.w - 2.0 * ROW_PAD) * 0.36;
        if let Some(q) = self.row(title, sub, w) {
            self.ui.field(rect(q.right() - w, q.cy() - 18.0, w, 36.0), f, hint, None, 13.0);
            if let Some(s) = self.ui.out.spots.last_mut() {
                s.detail = title.into();
            }
        }
    }
    fn note(&mut self, s: &str) {
        if !self.query.is_empty() {
            return;
        }
        let w = self.a.w - 8.0;
        let h = self.ui.p.shared().measure(s, 12.5, 500, Some(w)).1;
        let r = self.a.cut_top(h + 12.0);
        if !self.dry {
            self.ui.para(s, rect(r.x + 4.0, r.y + 4.0, w, h), 12.5, self.ui.c.dim);
        }
    }
}

macro_rules! picks {
    ($cur:expr, $a:ident . $b:ident; $($label:expr => $val:expr),+ $(,)?) => {
        &[$(($label, $cur == $val, Rc::new(|c: &mut Config| c.$a.$b = $val) as Change)),+]
    };
}

pub fn island_name(i: Island) -> &'static str {
    match i {
        Island::Status => tr("Clock and status"),
        Island::Clock => tr("Clock"),
        Island::Activity => tr("Live activity"),
        Island::Tray => tr("Tray icons"),
        Island::Pill => tr("Pill"),
        Island::Apps => tr("Apps"),
        Island::Memory => tr("Memory"),
        Island::Cpu => tr("Processor"),
        Island::Disk => tr("Disks"),
        Island::Network => tr("Network"),
        Island::Ai => tr("AI limits"),
        Island::Github => "GitHub",
        Island::ScreenTime => tr("Screen time"),
        Island::Wallpaper => tr("Wallpaper"),
        Island::ShowDesktop => tr("Show desktop"),
    }
}

fn rows(l: &mut List, p: Page) {
    let st = l.ui.st;
    let cfg = &st.cfg;
    match p {
        Page::General => {
            l.section(tr("Start with your PC"));
            l.switch(tr("Start with Windows"), tr("Lumo is there as soon as you sign in"), st.autostart, Act::Autostart(!st.autostart));
            l.toggle(tr("Replace the taskbar"), tr("The Windows taskbar hides while this runs"), cfg.general.replace_taskbar, |c| c.general.replace_taskbar ^= true);

            l.section(tr("Language"));
            let all = lumo_core::i18n::locales();
            let label = lumo_core::i18n::find(&cfg.general.language).map_or(tr("Auto"), |l| l.name());
            let widest = all.iter().map(|l| l.name()).chain([tr("Auto")]).map(|n| l.ui.p.measure(n, 13.0, 600)).fold(0.0, f32::max);
            l.select(tr("Language"), tr("Auto follows Windows"), label, widest, Menu::Language);
            l.field(tr("What to call you"), "", Field::Name, st.user.split(' ').next().unwrap_or(""));
            l.pick(tr("Clock"), "", picks!(cfg.general.clock, general.clock; tr("Automatic") => Clock::Auto, tr("24 h") => Clock::H24, tr("12 h") => Clock::H12));
            l.toggle(tr("Week starts on Monday"), "", cfg.general.week_starts_monday, |c| c.general.week_starts_monday ^= true);

            l.section(tr("Size and motion"));
            l.pick(
                tr("Size of Lumo"),
                tr("Auto follows the size set in Windows"),
                picks!(
                    cfg.general.size,
                    general.size;
                    tr("Small") => Size::Small,
                    tr("Auto") => Size::Auto,
                    tr("Big") => Size::Big,
                    tr("Huge") => Size::Huge
                ),
            );
            l.pick(
                tr("How everything moves"),
                tr("Spring bounce across bars, notifications, and panels"),
                picks!(
                    cfg.look.style,
                    look.style;
                    tr("Fluid") => MotionStyle::Fluid,
                    tr("Springy") => MotionStyle::Springy,
                    tr("Calm") => MotionStyle::Calm
                ),
            );
            l.toggle(
                tr("App open and close animation"),
                tr("Off goes back to the basic Windows one"),
                cfg.look.window_anim,
                |c| c.look.window_anim ^= true,
            );

            l.section(tr("Setup backup & share"));
            bundle_share_card(l);
        }
        Page::Look => {
            l.section(tr("Themes"));
            theme_studio(l);
            l.pick(tr("Theme"), tr("Dark, light, or follow Windows"), picks!(cfg.look.theme, look.theme; tr("Dark") => Theme::Dark, tr("Light") => Theme::Light, tr("Like Windows") => Theme::Auto));
            l.section(tr("Surface and type"));
            l.pick(
                tr("Background"),
                tr("Solid matte, live blur, or wallpaper"),
                picks!(cfg.look.glass, look.glass; tr("Solid") => Glass::Solid, tr("Live") => Glass::Live, tr("Wallpaper") => Glass::Wallpaper),
            );
            l.toggle(tr("Subtle panel outline"), tr("Flat hairline border around panels"), cfg.look.outline, |c| c.look.outline ^= true);
            if cfg.look.glass != Glass::Solid {
                if let Some(q) = l.row(tr("Tint"), tr("How strongly the glass is coloured"), 230.0) {
                    let r = rect(q.right() - 220.0, q.cy() - 15.0, 220.0, 30.0);
                    l.ui.slider(r, (cfg.look.tint - 0.3) / 0.65, None, tr("Tint"), Slide::Tint);
                }
            }
            l.field(tr("Typeface"), "Google Sans Flex", Field::Font, "Google Sans Flex");
            l.section(tr("Motion"));
            l.toggle(tr("Bouncy animations"), tr("GPU-composited springs everywhere"), cfg.look.animations, |c| c.look.animations ^= true);
            l.pick(tr("Speed"), "", picks!(cfg.look.speed, look.speed; tr("Relaxed") => MotionSpeed::Relaxed, tr("Normal") => MotionSpeed::Normal, tr("Snappy") => MotionSpeed::Snappy));
            l.toggle(tr("Scroll long titles"), "", cfg.look.marquee, |c| c.look.marquee ^= true);
            l.toggle(tr("Colour from the album cover"), "", cfg.look.album_colour, |c| c.look.album_colour ^= true);
        }
        Page::Panels => {
            panels_gallery(l);
        }
        Page::Bar => {
            l.section(tr("Position"));
            l.pick(tr("Place on the screen"), "", picks!(cfg.bar.edge, bar.edge; tr("Bottom") => Edge::Bottom, tr("Top") => Edge::Top));
            l.toggle(tr("On every screen"), "", cfg.bar.all_screens, |c| c.bar.all_screens ^= true);
            if cfg.bar.all_screens {
                l.pick(
                    tr("Open apps"),
                    tr("On the bar of each screen"),
                    picks!(cfg.bar.apps_on, bar.apps_on; tr("All") => AppsOn::Everywhere, tr("All on main") => AppsOn::MainAndOwn, tr("Only its own") => AppsOn::Own),
                );
            }
            l.toggle(tr("Floating panels"), tr("Open panels without moving the icons on the bar"), cfg.bar.floating_panels, |c| c.bar.floating_panels ^= true);
            l.toggle(
                tr("Center Start & Search"),
                tr("Float Start and Search in the center without covering the bar"),
                cfg.bar.center_start,
                |c| c.bar.center_start ^= true,
            );
            l.pick(
                tr("Group click"),
                tr("How taskbar app groups open when clicked"),
                picks!(cfg.bar.group_open, bar.group_open; tr("Popup") => GroupOpen::Popup, tr("Inline") => GroupOpen::Inline),
            );
            l.pick(
                tr("Hide by itself"),
                tr("Touch the screen edge to bring it back"),
                picks!(cfg.bar.hide, bar.hide; tr("Never") => Hide::Never, tr("When in the way") => Hide::Covered, tr("Always") => Hide::Always),
            );
            match cfg.bar.hide {
                Hide::Never => l.toggle(tr("Keep space for the bar"), tr("Maximised windows end above it"), cfg.bar.reserve_space, |c| c.bar.reserve_space ^= true),
                Hide::Covered => l.note(tr("The bar leaves while a window reaches it. The pill still comes out for notifications, codes and the volume.")),
                Hide::Always => l.note(tr("The pill still comes out for notifications, codes and the volume.")),
            }
            l.section(tr("Islands"));
            l.note(tr("Drag any island along the bar — or up/down to place pills on both Top and Bottom edges independently."));
            l.button(tr("Tray icons"), "", tr("Choose"), Act::Open(What::Quick(Quick::Tray)));
            for i in Island::ALL.iter().copied().filter(|i| !i.fixed() && *i != Island::Tray) {
                let on = cfg.bar.order.contains(&i);
                let only_one = on && cfg.bar.order.len() <= 1;
                let sub = if only_one { tr("Keep at least one island on the bar") } else { "" };
                let is_top = cfg.bar.edge_for(i) == Edge::Top;
                let ctl_w = if on { 168.0 } else { 52.0 };
                if let Some(r) = l.card(island_name(i), sub, ctl_w) {
                    if on {
                        let seg_r = rect(r.right() - ROW_PAD - 46.0 - 12.0 - 108.0, r.cy() - 14.0, 108.0, 28.0);
                        let items = [
                            (tr("Top").to_string(), is_top, Act::SetIslandEdge(i, FloatEdge::Top)),
                            (tr("Bottom").to_string(), !is_top, Act::SetIslandEdge(i, FloatEdge::Bottom)),
                        ];
                        l.ui.segments(seg_r, &items);
                    }
                    let act = Act::Set(Rc::new(move |c| {
                        if on {
                            if c.bar.order.len() > 1 {
                                c.bar.order.retain(|x| *x != i);
                            }
                        } else if !c.bar.order.contains(&i) {
                            c.bar.order.push(i);
                        }
                    }));
                    let sw_r = rect(r.right() - ROW_PAD - 46.0, r.cy() - 13.0, 46.0, 26.0);
                    let (track, thumb) = l.ui.c.toggle_colors(on);
                    l.ui.p.fill(sw_r, 13.0, track);
                    let tx = if on { sw_r.right() - 13.0 } else { sw_r.x + 13.0 };
                    l.ui.p.circle(tx, sw_r.cy(), 9.5, thumb);
                    l.ui.spot(sw_r, island_name(i), 13.0, act).role = Role::Toggle(on);
                }
            }
            if cfg.bar.order.contains(&Island::Disk) {
                l.pick(tr("On the disk island"), "", picks!(cfg.bar.disk, bar.disk; tr("Free space") => DiskShows::Free, tr("Activity") => DiskShows::Activity));
            }
            l.section(tr("Apps"));
            l.pick(
                tr("Start icon"),
                "",
                picks!(
                    cfg.bar.start_icon,
                    bar.start_icon;
                    "Windows" => StartIcon::WindowsBlue,
                    tr("Accent") => StartIcon::WindowsAccent,
                    "Lumo" => StartIcon::Smooth
                ),
            );
            l.pick(
                tr("Active app indicator"),
                "",
                picks!(
                    cfg.bar.indicator,
                    bar.indicator;
                    tr("Accent") => Indicator::Accent,
                    tr("Blue") => Indicator::Blue,
                    tr("White") => Indicator::White
                ),
            );
            l.pick(
                tr("Center pill at rest"),
                tr("What the middle pill shows when nothing is playing"),
                picks!(
                    cfg.bar.idle,
                    bar.idle;
                    tr("Date") => PillIdle::Date,
                    tr("Weather") => PillIdle::Weather,
                    tr("Date & weather") => PillIdle::DateWeather,
                    tr("Greeting") => PillIdle::Greeting,
                    tr("Icon only") => PillIdle::Nothing
                ),
            );
            l.toggle(tr("Search button"), "", cfg.bar.show_search, |c| c.bar.show_search ^= true);
            l.toggle(tr("Task View button"), "", cfg.bar.show_switcher, |c| c.bar.show_switcher ^= true);
            l.toggle(tr("Clipboard button"), "", cfg.bar.show_clips, |c| c.bar.show_clips ^= true);
            if let Some(q) = l.row(tr("Bar height"), "", 250.0) {
                let bh = cfg.bar.height;
                let slider = rect(q.right() - 198.0, q.cy() - 14.0, 132.0, 28.0);
                let range = Bar::HEIGHT_MAX - Bar::HEIGHT_MIN;
                l.ui.slider(slider, (bh - Bar::HEIGHT_MIN) / range, None, tr("Bar height"), Slide::BarHeight);
                let color = l.ui.c.text;
                l.ui.right(&format!("{} px", bh as u32), rect(q.right() - 58.0, q.y, 58.0, q.h), 12.5, 400, color);
            }
            if let Some(q) = l.row(tr("Island gap"), "", 250.0) {
                let bg = cfg.bar.gap;
                let slider = rect(q.right() - 198.0, q.cy() - 14.0, 132.0, 28.0);
                let range = Bar::GAP_MAX - Bar::GAP_MIN;
                l.ui.slider(slider, (bg - Bar::GAP_MIN) / range, None, tr("Island gap"), Slide::BarGap);
                let color = l.ui.c.text;
                l.ui.right(&format!("{} px", bg as u32), rect(q.right() - 58.0, q.y, 58.0, q.h), 12.5, 400, color);
            }
            l.toggle(tr("Middle-click to close an app"), tr("Closes all its windows instead of opening a new one"), cfg.bar.middle_click_closes, |c| c.bar.middle_click_closes ^= true);
            if let Some(q) = l.row(tr("App icon size"), "", 250.0) {
                let size = cfg.bar.icon_size;
                let slider = rect(q.right() - 198.0, q.cy() - 14.0, 132.0, 28.0);
                let range = Bar::ICON_SIZE_MAX - Bar::ICON_SIZE_MIN;
                l.ui.slider(slider, (size - Bar::ICON_SIZE_MIN) / range, None, tr("App icon size"), Slide::IconSize);
                let color = l.ui.c.text;
                l.ui.right(&format!("{} px", size as u32), rect(q.right() - 58.0, q.y, 58.0, q.h), 12.5, 400, color);
            }
            l.toggle(tr("Magnify icons"), "", cfg.bar.magnify, |c| c.bar.magnify ^= true);
            if cfg.bar.magnify {
                if let Some(q) = l.row(tr("Magnification strength"), "", 250.0) {
                    let mag = cfg.bar.magnify_scale;
                    let slider = rect(q.right() - 198.0, q.cy() - 14.0, 132.0, 28.0);
                    let range = Bar::MAGNIFY_MAX - Bar::MAGNIFY_MIN;
                    l.ui.slider(slider, (mag - Bar::MAGNIFY_MIN) / range, None, tr("Magnification strength"), Slide::Magnify);
                    let color = l.ui.c.text;
                    l.ui.right(&format!("{mag:.2}×"), rect(q.right() - 58.0, q.y, 58.0, q.h), 12.5, 400, color);
                }
            }
            l.toggle(tr("Wave hover"), tr("Icons lift and part in a smooth wave under the pointer"), cfg.bar.wave, |c| c.bar.wave ^= true);
            l.toggle(tr("Liquid stretch"), tr("Venom-style elastic stretch and merge for highlights, dots and panels"), cfg.bar.venom, |c| c.bar.venom ^= true);
            l.toggle(tr("Show names while pointing"), "", cfg.bar.labels, |c| c.bar.labels ^= true);
            for id in &cfg.bar.hidden_apps {
                let k = id.clone();
                l.button(&st.app_name(id), tr("Hidden from the bar"), tr("Show again"), Act::Set(Rc::new(move |c| c.bar.hidden_apps.retain(|x| *x != k))));
            }
        }
        Page::Wallpaper => {
            wallpaper_studio(l);
        }
        Page::Cursors => {
            cursors_studio(l);
        }
        Page::Music => {
            l.section(tr("In the bar"));
            live_music_bar_preview(l);
            l.toggle(tr("Music"), tr("Show playing tracks in the bar and Home panel"), cfg.home.media, |c| c.home.media ^= true);
            l.toggle(tr("Colour from the album cover"), tr("Tint the player and waveform from the album art"), cfg.look.album_colour, |c| c.look.album_colour ^= true);
            l.toggle(tr("Scroll long titles"), "", cfg.look.marquee, |c| c.look.marquee ^= true);
            l.section(tr("The player"));
            music_style_gallery(l);
        }
        Page::Alerts => {
            l.section(tr("Notifications"));
            notification_placement_picker(l);
            l.toggle(tr("Soft pulse"), tr("Gentle expanding glass halo when a new notification arrives"), cfg.alerts.pulse, |c| c.alerts.pulse ^= true);
            l.toggle(tr("Do not disturb"), tr("New ones wait quietly in the home panel"), cfg.alerts.do_not_disturb, |c| c.alerts.do_not_disturb ^= true);
            l.pick(tr("For how long"), "", picks!(cfg.alerts.seconds, alerts.seconds; tr("4 s") => 4, tr("6 s") => 6, tr("10 s") => 10, tr("20 s") => 20));
            l.toggle(tr("Offer login codes"), tr("A code from a message is one click from the clipboard"), cfg.alerts.codes, |c| c.alerts.codes ^= true);
            l.toggle(tr("Screenshots"), tr("Show a clean screenshot card with countdown dismiss"), cfg.alerts.shots, |c| c.alerts.shots ^= true);
            l.toggle(tr("Live downloads & copies"), tr("Show active browser downloads and Explorer copies on the center pill"), cfg.alerts.live_transfers, |c| c.alerts.live_transfers ^= true);
            l.toggle(tr("Bluetooth battery alerts"), tr("Alert when Bluetooth headphones, gamepads, or mice connect or drop below 15%"), cfg.alerts.bt_battery_alerts, |c| c.alerts.bt_battery_alerts ^= true);
            l.section(tr("Live calls and parties"));
            l.toggle(tr("Live call and party pill"), tr("Discord, Xbox Party, Teams, Zoom, and screen recordings"), cfg.alerts.live_calls, |c| c.alerts.live_calls ^= true);
            l.toggle(tr("Keep live activities visible"), tr("Keep calls and recordings floating when the bar hides"), cfg.alerts.keep_live_visible, |c| c.alerts.keep_live_visible ^= true);
            l.toggle(tr("Call join banners"), "", cfg.alerts.call_banners, |c| c.alerts.call_banners ^= true);
            l.button(tr("Preview notification"), "", tr("Test toast"), Act::PreviewToast);
            l.button(tr("Preview live call"), "", tr("Test party"), Act::PreviewCall);
            l.button(tr("Preview recording"), "", tr("Test recording"), Act::PreviewRecording);
            l.section("T3 Code");
            l.pick(
                tr("Agents"),
                if st.found.t3.is_some() { tr("The pill tells, a click opens the thread") } else { tr("T3 Code is not on this computer") },
                picks!(cfg.alerts.agents, alerts.agents; tr("Off") => Agents::Off, tr("When needed") => Agents::Needed, tr("Also when done") => Agents::All),
            );
            l.section(tr("From other programs"));
            for id in &cfg.alerts.muted {
                let k = id.clone();
                l.button(&st.app_name(id), tr("Muted"), tr("Unmute"), Act::Set(Rc::new(move |c| c.alerts.muted.retain(|x| *x != k))));
            }
            if st.notes_denied {
                l.button(tr("Windows is not sharing notifications"), tr("Allow access in Windows settings"), tr("Open settings"), Act::Url("ms-settings:privacy-notifications".into()));
            }
            l.button(tr("Windows shows its own banners too"), tr("You can switch them off there"), tr("Open settings"), Act::Url("ms-settings:notifications".into()));
        }
        Page::Capture => {
            l.section(tr("Screenshots"));
            l.pick(
                "Quality",
                "Lossless PNG or crisp JPEG compression for saved screenshots",
                picks!(
                    cfg.capture.shot_quality,
                    capture.shot_quality;
                    "Lossless" => ShotQuality::Lossless,
                    "High" => ShotQuality::High,
                    "Balanced" => ShotQuality::Balanced,
                    "Compact" => ShotQuality::Compact
                ),
            );
            l.toggle("Open editor after capture", "Annotate, blur, or crop right inside Lumo", cfg.capture.shot_open_editor, |c| c.capture.shot_open_editor ^= true);
            l.toggle("Copy to clipboard automatically", "Ready to paste with Ctrl+V immediately", cfg.capture.shot_copy_clipboard, |c| c.capture.shot_copy_clipboard ^= true);
            l.toggle("Include cursor", "Draw the mouse pointer inside captured screenshots", cfg.capture.shot_include_cursor, |c| c.capture.shot_include_cursor ^= true);
            l.toggle("Replace Win+Shift+S", "Launch Lumo's native screenshot overlay instead of Snipping Tool", cfg.capture.replace_win_shift_s, |c| c.capture.replace_win_shift_s ^= true);

            l.section("Screen recording");
            l.pick(
                "Smoothness",
                "Target capture frame rate for MP4 recordings",
                picks!(
                    cfg.capture.rec_fps,
                    capture.rec_fps;
                    "30 fps" => RecFps::Fps30,
                    "60 fps" => RecFps::Fps60,
                    "120 fps" => RecFps::Fps120
                ),
            );
            l.pick(
                "Quality",
                "Video bitrate target scaled to resolution and frame rate",
                picks!(
                    cfg.capture.rec_quality,
                    capture.rec_quality;
                    "Compact" => RecQuality::Compact,
                    "Balanced" => RecQuality::Balanced,
                    "High" => RecQuality::High,
                    "Ultra" => RecQuality::Ultra
                ),
            );
            l.pick(
                "Resolution",
                "Output size for recorded videos",
                picks!(
                    cfg.capture.rec_resolution,
                    capture.rec_resolution;
                    "Native" => RecResolution::Native,
                    "1080p" => RecResolution::P1080,
                    "720p" => RecResolution::P720
                ),
            );
            l.toggle("Hardware GPU encoding", "Use Media Foundation GPU encoder with automatic software fallback", cfg.capture.rec_hardware_encode, |c| c.capture.rec_hardware_encode ^= true);
            l.toggle("Record system audio", "Capture desktop playback via WASAPI loopback", cfg.capture.rec_audio_system, |c| c.capture.rec_audio_system ^= true);
            l.toggle("Record microphone", "Mix default microphone input into recordings", cfg.capture.rec_audio_mic, |c| c.capture.rec_audio_mic ^= true);
            l.toggle("Show cursor", "Include the mouse cursor in recorded video", cfg.capture.rec_include_cursor, |c| c.capture.rec_include_cursor ^= true);
            l.toggle("Shortcut Win+Shift+R", "Start a screen recording from anywhere", cfg.capture.shortcut_record, |c| c.capture.shortcut_record ^= true);

            l.section("Quick test");
            l.button("Take screenshot", "Launch Lumo's native region & window capture", tr("Screenshot"), Act::StartCapture(CaptureMode::Region));
            l.button("Record screen", "Capture smooth MP4 video with live bar controls", tr("Record"), Act::StartCapture(CaptureMode::Record));
        }
        Page::Windows => {
            l.section("Alt+Tab");
            l.toggle(tr("Lumo's switcher"), tr("Live window switcher; type to filter, Del closes"), cfg.general.alt_tab, |c| c.general.alt_tab ^= true);
            l.toggle(tr("App open and close animation"), tr("Smoothly glide windows into their taskbar icon"), cfg.look.window_anim, |c| c.look.window_anim ^= true);
            l.section(tr("Spaces"));
            l.button(tr("Spaces"), tr("Launch and tile groups of apps in one go"), tr("Open"), Act::Open(What::Spaces));
            l.button(tr("Tile the windows"), tr("Arrange open windows cleanly side by side"), tr("Tile"), Act::TileWindows);
        }
        Page::Everyday => {
            home_rows(l);
            search_rows(l);
            feeds_rows(l);
            ai_rows(l);
        }
        Page::Home => home_rows(l),
        Page::Search => search_rows(l),
        Page::Ai => ai_rows(l),
        Page::Feeds => feeds_rows(l),
        Page::Keys => {
            l.section(tr("Taken over from Windows"));
            l.toggle(tr("Windows key"), tr("Start, Win+1–9, Win+A, Win+N, Win+B, Win+S"), cfg.general.win_key, |c| c.general.win_key ^= true);
            l.toggle("Alt+Tab", tr("Live window switcher; type to filter, Del closes"), cfg.general.alt_tab, |c| c.general.alt_tab ^= true);
            l.toggle(tr("Volume keys"), tr("The pill shows the volume instead of the Windows bubble"), cfg.general.media_keys, |c| c.general.media_keys ^= true);
            l.toggle(
                "Win+V",
                if cfg.feeds.clipboard { tr("What you copied, with pictures and a search") } else { tr("Needs “Remember what I copy”, under Privacy") },
                cfg.general.clips_key,
                |c| c.general.clips_key ^= true,
            );
            l.section(tr("Quick commands"));
            for &cmd in ShortcutCmd::ALL {
                let capturing = st.capturing_shortcut == Some(cmd);
                let b = cfg.keys.commands.get(cmd);
                let lbl = tr(cmd.label());
                let sub = if capturing {
                    tr("Press any 2-key combo (Esc to cancel)")
                } else {
                    tr("Click shortcut to rebind")
                };
                if let Some(mut q) = l.row(lbl, sub, 224.0) {
                    let c = l.ui.c;
                    if b.is_enabled() && !capturing {
                        let clr = q.cut_right(26.0).center(24.0, 24.0);
                        l.ui.p.circle(clr.cx(), clr.cy(), 12.0, c.well);
                        l.ui.p.icon(g::CLOSE, clr, 11.5, c.dim);
                        l.ui.spot(clr, tr("Clear"), 12.0, Act::ShortcutClear(cmd)).tip = Some(tr("Clear").into());
                        q.cut_right(6.0);
                    }
                    let pill_txt = if capturing {
                        tr("Press keys…").to_string()
                    } else if b.is_enabled() {
                        lumo_platform::keys::format_shortcut(b.mods, b.vk)
                    } else {
                        tr("Not set").to_string()
                    };
                    let pw = (l.ui.p.measure(&pill_txt, 12.0, 700).ceil() + 24.0).clamp(84.0, 176.0);
                    let pill = q.cut_right(pw).center(pw, 28.0);
                    let (bg, fg) = if capturing {
                        (c.accent, c.on_accent)
                    } else if b.is_enabled() {
                        (c.track, c.text)
                    } else {
                        (c.well, c.faint)
                    };
                    l.ui.p.fill(pill, 10.0, bg);
                    if capturing {
                        l.ui.p.stroke(pill, 10.0, 1.4, c.accent);
                    }
                    l.ui.center(&pill_txt, pill.inset(6.0, 0.0), 12.0, 700, fg);
                    let act = if capturing { Act::ShortcutCancelCapture } else { Act::ShortcutStartCapture(cmd) };
                    l.ui.spot(pill, &pill_txt, 10.0, act);
                }
            }
            l.button(tr("Reset defaults"), tr("Restore default 2-key Ctrl shortcuts"), tr("Reset"), Act::ShortcutResetAll);

            l.section(tr("All shortcuts"));
            for (k, t) in [
                ("Win", tr("Start and search")),
                ("Win + 1…9", tr("Open or switch to an app on the bar")),
                ("Win + Shift + 1…9", tr("New window of that app")),
                ("Win + Alt + 1…9", tr("Launch a Space")),
                ("Win + A", tr("Quick settings")),
                ("Win + N", tr("Notifications")),
                ("Win + B", tr("Apps in the background")),
                ("Win + V", tr("What you copied")),
                ("Win + Ctrl + V", tr("Sound")),
                ("Alt + Tab", tr("Switch windows")),
                ("Ctrl + ↵", tr("Open a result as administrator")),
                ("Esc", tr("Close")),
            ] {
                if let Some(q) = l.row(t, "", 190.0) {
                    let w = l.ui.p.measure(k, 12.5, 600) + 20.0;
                    let r = rect(q.right() - w, q.cy() - 13.0, w, 26.0);
                    l.ui.p.fill(r, 8.0, l.ui.c.track);
                    l.ui.center(k, r, 12.5, 600, l.ui.c.dim);
                }
            }
            l.note(tr("While a window that runs as administrator is in front, Windows keeps these keys to itself."));
        }
        Page::Gaming => {
            l.section(tr("Gaming"));
            l.toggle(
                tr("Step aside for games"),
                tr("Hides the bar in full-screen games. Win and Alt+Tab follow your shortcut settings"),
                cfg.games.step_aside,
                |c| c.games.step_aside ^= true,
            );
            l.toggle(tr("Live call and party pill"), tr("Xbox Party, Discord, and screen recordings"), cfg.alerts.live_calls, |c| c.alerts.live_calls ^= true);
            l.toggle(tr("Keep live activities visible"), tr("Keep party controls accessible when the bar hides"), cfg.alerts.keep_live_visible, |c| c.alerts.keep_live_visible ^= true);
        }
        Page::Privacy => {
            l.section(tr("What stays here"));
            l.note(tr("There is no account and no tracking. Notes, clipboard and screen time live in one folder on this PC and are never sent anywhere."));
            l.note(tr("Login codes are forgotten when Lumo closes, unless you pin one. Notifications are only read while the home panel, the pill or login codes need them."));
            l.toggle(tr("Remember what I copy"), tr("Passwords from password managers are always skipped"), cfg.feeds.clipboard, |c| c.feeds.clipboard ^= true);
            l.section(tr("What goes online"));
            l.note(tr("GitHub is asked for new versions, unless you switch that off. The rest only if you switch it on: weather (Open-Meteo), calendars at the addresses you add, public contributions from GitHub. Web searches open in your browser."));
            l.button(tr("Your data"), "", tr("Open folder"), Act::Url(lumo_platform::util::data_dir().to_string_lossy().into_owned()));
        }
        Page::About => {
            l.section(lumo_core::APP);
            let u = &st.update;
            let title = format!("{} {}", tr("Version"), Version::own());
            let last = || u.looked.map_or(String::new(), |t| tr("looked at {}").replace("{}", &st.clock(minutes(t))));
            match (&u.stage, u.newer()) {
                (Stage::Fetching(_) | Stage::Ready, _) => drop(l.row(&title, tr("Fetching the new version"), 0.0)),
                (_, Some(r)) => l.button(&title, &tr("Lumo {} is here").replace("{}", &r.version.to_string()), tr("See what is new"), Act::Open(What::Update)),
                (Stage::Looking, _) => drop(l.row(&title, tr("Looking for a new version…"), 0.0)),
                (Stage::Failed(e), _) => l.button(&title, e, tr("Look again"), Act::LookForUpdate),
                (Stage::Rest, None) if u.looked.is_some() => l.button(&title, &format!("{} · {}", tr("This is the newest version"), last()), tr("Look again"), Act::LookForUpdate),
                (Stage::Rest, None) => l.button(&title, "", tr("Look for a new one"), Act::LookForUpdate),
            }
            l.button(tr("What's New"), tr("See recent improvements and changes"), tr("What's New"), Act::ChangelogOpen);
            l.toggle(tr("Look for new versions"), tr("Asks GitHub a few times a day; nothing is installed by itself"), cfg.general.updates, |c| c.general.updates ^= true);
            l.note(tr("Free software under the GPL 3.0 licence. An independent project, not connected with Microsoft."));
            l.button(tr("Quit"), tr("The Windows taskbar comes back at once"), tr("Quit"), Act::Quit);
        }
    }
}

fn home_rows(l: &mut List) {
    let cfg = &l.ui.st.cfg;
    l.section(tr("What the pill opens"));
    l.toggle(tr("Timer and focus"), "", cfg.home.timer, |c| c.home.timer ^= true);
    l.toggle(tr("Stash"), tr("Remembers what you copied"), cfg.home.stash, |c| c.home.stash ^= true);
    l.toggle(tr("To do"), "", cfg.home.todo, |c| c.home.todo ^= true);
    l.toggle(tr("Notifications"), "", cfg.home.notifications, |c| c.home.notifications ^= true);
    l.toggle(tr("Calendar"), "", cfg.home.calendar, |c| c.home.calendar ^= true);
    l.pick(tr("Focus"), "", picks!(cfg.home.focus_minutes, home.focus_minutes; "15" => 15, "25" => 25, "45" => 45, "60" => 60, "90" => 90));
}

fn search_rows(l: &mut List) {
    let cfg = &l.ui.st.cfg;
    l.section(tr("Search"));
    l.pick(
        tr("Search the web with"),
        "",
        picks!(cfg.search.engine, search.engine; "Google" => Engine::Google, "DuckDuckGo" => Engine::DuckDuckGo, "Bing" => Engine::Bing, "Brave" => Engine::Brave),
    );
    l.toggle(tr("Find files"), tr("Uses the index Windows already keeps"), cfg.search.files, |c| c.search.files ^= true);
    l.toggle(tr("Show recent files"), "", cfg.search.recent, |c| c.search.recent ^= true);
    l.toggle(tr("Show all apps"), tr("Without them only the pinned ones; search still finds everything"), cfg.search.all_apps, |c| c.search.all_apps ^= true);
}

fn feeds_rows(l: &mut List) {
    let st = l.ui.st;
    let cfg = &st.cfg;
    l.section(tr("Weather"));
    match &cfg.weather.town {
        Some(t) => l.button(&t.name, &t.region, tr("Remove"), Act::Set(Rc::new(|c| c.weather.town = None))),
        None => {
            l.button(tr("Auto-detect location"), tr("Finds your local weather automatically"), tr("Refresh"), Act::RefreshWeather);
            l.field(tr("Town"), tr("Weather comes from Open-Meteo once you choose one"), Field::Town, tr("Search for a town"));
            for t in st.towns.iter().take(6) {
                l.button(&t.name, &t.region, tr("Choose"), Act::Town(t.clone()));
            }
        }
    }
    l.pick(tr("Units"), "", picks!(cfg.weather.units, weather.units; "°C" => Units::Celsius, "°F" => Units::Fahrenheit));
    l.section(tr("Calendars"));
    for (i, u) in cfg.feeds.calendars.iter().enumerate() {
        l.button(
            &short_url(u),
            tr("Refreshes every half hour"),
            tr("Remove"),
            Act::Set(Rc::new(move |c| {
                if i < c.feeds.calendars.len() {
                    c.feeds.calendars.remove(i);
                }
            })),
        );
    }
    l.field(tr("Add a calendar"), tr("Private .ics address from Google, Outlook or Apple"), Field::Calendar, "https://…");
    l.section(tr("Accounts"));
    l.field("GitHub", tr("Shows public contributions of this user"), Field::Github, tr("User name"));
}

fn ai_rows(l: &mut List) {
    let st = l.ui.st;
    let cfg = &st.cfg;
    l.section(tr("Connected accounts"));

    // Unified Connected Accounts summary card with authentic original-brand chips + Manage accounts CTA.
    if l.matches(tr("Connected accounts"), "AI Passwords Mail Antigravity Claude Codex Copilot Gemini Bitwarden Proton Pass accounts") {
        let card = l.a.cut_top(76.0).inset(0.0, 4.0);
        if !l.dry {
            let c = l.ui.c;
            let rad = c.card_radius.min(ROW_RADIUS);
            l.ui.p.fill(card, rad, c.card);
            if c.pack == Pack::Ink {
                l.ui.p.stroke(card, rad, 1.0, c.line);
            }
            let mut inner = card.inset(ROW_PAD, 10.0);
            let btn_lbl = tr("Manage accounts");
            let bw = (l.ui.p.measure(btn_lbl, 12.5, 700).ceil() + 28.0).clamp(132.0, 210.0);
            let btn = inner.cut_right(bw).center(bw, 34.0);
            l.ui.p.fill(btn, 17.0, c.accent);
            l.ui.center(btn_lbl, btn, 12.5, 700, c.on_accent);
            l.ui.spot(btn, btn_lbl, 17.0, Act::OpenAccounts(AccountsTab::Ai));
            inner.cut_right(12.0);

            let mut brands: Vec<Brand> = cfg.ai.connections.iter().map(|a| brand_for_ai(a.provider)).collect();
            for v in &cfg.vault.accounts {
                brands.push(brand_for_vault(v.provider));
            }
            if brands.is_empty() {
                brands = vec![Brand::Antigravity, Brand::Claude, Brand::Codex, Brand::Copilot, Brand::Bitwarden, Brand::ProtonPass];
            }
            let top = inner.cut_top(24.0);
            let mut bx = top.x;
            for b in brands.into_iter().take(7) {
                if bx + 24.0 > top.right() {
                    break;
                }
                let slot = rect(bx, top.y, 24.0, 24.0);
                l.ui.p.fill(slot, 7.5, brand_color(b).alpha(if c.dark { 0.18 } else { 0.12 }));
                if b == Brand::Copilot {
                    draw_brand(l.ui.p, slot.center(16.0, 16.0), b);
                } else {
                    draw_app_brand(l.ui.p, st, slot.center(16.0, 16.0), b);
                }
                bx += 28.0;
            }
            inner.cut_top(4.0);
            let total = cfg.ai.connections.len() + cfg.vault.accounts.len() + st.mail_accounts().len();
            let sub = if total == 0 {
                tr("AI, Bitwarden, Proton Pass, and Mail in one place").to_string()
            } else {
                format!(
                    "{} · {} · {}",
                    tr("AI"),
                    tr("Passwords"),
                    tr("Mail")
                )
            };
            l.ui.text(&sub, inner, 12.0, 500, c.dim);
        }
    }

    l.switch(
        tr("Show AI island"),
        tr("Animated floating island with live working status and limits"),
        cfg.ai.show_island,
        Act::ToggleAiIsland,
    );
}

/// Paint single-line text strictly within `r.w` (truncating with `…` if needed) so miniature
/// live illustrations never emit `does not fit` warnings at any DPI scale or locale.
fn draw_fit(ui: &Ui, s: &str, r: Rect, size: f32, weight: u16, col: Color, align: Align) {
    if r.w < 5.0 || s.is_empty() {
        return;
    }
    let avail = (r.w - 1.5).max(0.0);
    if ui.p.measure(s, size, weight) <= avail {
        ui.p.text(s, r, Ui::style(size, weight, col, align));
        return;
    }
    let ell = "…";
    let ell_w = ui.p.measure(ell, size, weight);
    if ell_w > avail {
        return;
    }
    let mut best = 0usize;
    for (idx, ch) in s.char_indices() {
        let end = idx + ch.len_utf8();
        if ui.p.measure(&s[..end], size, weight) + ell_w <= avail {
            best = end;
        } else {
            break;
        }
    }
    if best > 0 {
        let clipped = format!("{}…", s[..best].trim_end());
        ui.p.text(&clipped, r, Ui::style(size, weight, col, align));
    }
}

/// Draw a miniature wallpaper + luminous cosmic horizon backdrop inside `card`.
fn draw_desktop_backdrop(ui: &mut Ui, card: Rect, rad: f32) {
    let (st, c) = (ui.st, ui.c);
    let theme = st.cfg.look.color_theme;
    let (g_top, g_bot) = theme.card_gradient(c.dark);
    if let Some(bmp) = &st.wallpaper {
        ui.p.image(bmp, card, rad, 1.0);
        ui.p.fill(card, rad, Color::BLACK.alpha(if c.dark { 0.24 } else { 0.08 }));
    } else {
        // Deep horizon sky gradient + subtle curved atmospheric rim glow + crisp stars.
        let sky_top = if c.dark { g_top.mix(rgb(0x03050a), 0.55) } else { g_top.mix(rgb(0xdbeafe), 0.35) };
        let sky_mid = if c.dark { g_bot.mix(rgb(0x060a14), 0.45) } else { g_bot.mix(rgb(0xe0e7ff), 0.25) };
        let rim = c.accent.mix(Color::WHITE, if c.dark { 0.48 } else { 0.28 });
        ui.p.fill_gradient(
            card,
            rad,
            &[(0.0, sky_top), (0.64, sky_mid), (1.0, if c.dark { rgb(0x04060b) } else { sky_mid.mix(Color::WHITE, 0.2) })],
            false,
        );
        ui.p.clip(card);
        // Luminous planetary horizon rim glow matching the flagship Personalize wallpaper preview.
        let glow_cx = card.x + card.w * 0.46;
        let glow_cy = card.bottom() + card.w * 0.54;
        let base_r = card.w * 0.62;
        ui.p.circle(glow_cx, glow_cy, base_r + 14.0, rim.alpha(if c.dark { 0.06 } else { 0.14 }));
        ui.p.circle(glow_cx, glow_cy, base_r + 5.0, rim.alpha(if c.dark { 0.14 } else { 0.22 }));
        ui.p.circle(glow_cx, glow_cy, base_r + 1.2, Color::WHITE.alpha(if c.dark { 0.32 } else { 0.40 }));
        ui.p.circle(glow_cx, glow_cy, base_r - 0.8, if c.dark { rgb(0x040509) } else { g_bot.mix(Color::WHITE, 0.35) });
        // Crisp starry sky field in dark mode.
        if c.dark {
            for (fx, fy, sr, a) in [
                (0.06, 0.18, 1.0, 0.42),
                (0.13, 0.36, 0.8, 0.26),
                (0.21, 0.14, 1.2, 0.50),
                (0.31, 0.26, 0.9, 0.30),
                (0.40, 0.12, 1.1, 0.40),
                (0.48, 0.32, 0.8, 0.24),
                (0.56, 0.17, 1.2, 0.45),
                (0.65, 0.28, 0.9, 0.28),
                (0.75, 0.15, 1.0, 0.36),
                (0.84, 0.24, 1.1, 0.32),
                (0.92, 0.13, 0.9, 0.38),
                (0.17, 0.56, 0.8, 0.22),
                (0.36, 0.50, 0.9, 0.24),
            ] {
                ui.p.circle(card.x + card.w * fx, card.y + card.h * fy, sr, Color::WHITE.alpha(a));
            }
        }
        ui.p.unclip();
    }
    ui.p.stroke(card, rad, 1.0, c.line);
}

fn draw_mini_battery(ui: &Ui, r: Rect, pct: u8, charging: bool) {
    let c = ui.c;
    let body = rect(r.x, r.y, (r.w - 2.5).max(8.0), r.h);
    let nub = rect(body.right() + 0.8, r.cy() - r.h * 0.24, 1.8, r.h * 0.48);
    let stroke_col = if charging {
        c.good
    } else if pct <= 15 {
        c.bad
    } else {
        c.text.alpha(0.72)
    };
    let fill_col = if charging {
        c.good
    } else if pct <= 15 {
        c.bad
    } else {
        c.good
    };
    ui.p.stroke(body, 2.8, 1.0, stroke_col);
    ui.p.fill(nub, 0.9, stroke_col);
    let inner = body.inset(1.8, 1.8);
    let fw = (inner.w * (pct as f32 / 100.0).clamp(0.12, 1.0)).max(2.0);
    ui.p.fill(rect(inner.x, inner.y, fw, inner.h), 1.4, fill_col);
}

fn bar_surface_colors(ui: &Ui) -> (Color, Color) {
    let (cfg, c) = (&ui.st.cfg, ui.c);
    let fill = match cfg.look.glass {
        Glass::Solid => c.solid,
        Glass::Live => c.solid.alpha((cfg.look.tint * 0.94).clamp(0.46, 0.96)),
        Glass::Wallpaper => c.solid.mix(c.accent, 0.14).alpha((cfg.look.tint * 0.90).clamp(0.48, 0.94)),
    };
    let stroke = if cfg.look.outline {
        if c.dark { Color::WHITE.alpha(0.20) } else { c.line }
    } else if c.dark {
        Color::WHITE.alpha(0.08)
    } else {
        c.line.alpha(0.65)
    };
    (fill, stroke)
}

fn bar_island_radius(c: &lumo_core::color::Palette, h: f32) -> f32 {
    match c.pack {
        Pack::Graphite | Pack::Poster => (h * 0.28).clamp(5.0, 9.0),
        Pack::Ink => (h * 0.34).clamp(6.0, 10.0),
        _ => h / 2.0,
    }
}

/// Actual LIVE desktop + Smooth floating bar (+ optional floating Quick Settings panel on `Look`)
/// illustration. Reacts in real time to every bar & appearance setting (`edge`, `height`, `gap`,
/// `icon_size`, `order`, `start_icon`, `indicator`, `idle`, `show_search`, `show_switcher`,
/// `show_clips`, `glass`, `tint`, `outline`, `color_theme`, `wallpaper`, `track`, `cover`,
/// `levels`, `sound`, `battery`, `net`, `now`, `tasks`) and uses GPU-composited `Sprite`s so
/// movable parts glide & morph smoothly!
fn draw_live_desktop_preview(ui: &mut Ui, card: Rect, show_quick: bool) {
    let (st, c) = (ui.st, ui.c);
    let cfg = &st.cfg;
    let rad = 18.0;
    draw_desktop_backdrop(ui, card, rad);

    let (bar_fill, bar_stroke) = bar_surface_colors(ui);

    // Map real `cfg.bar.height` (34..54) & `cfg.bar.gap` (2..16) proportionally into miniature DIPs.
    let h_frac = ((cfg.bar.height - Bar::HEIGHT_MIN) / (Bar::HEIGHT_MAX - Bar::HEIGHT_MIN)).clamp(0.0, 1.0);
    let g_frac = ((cfg.bar.gap - Bar::GAP_MIN) / (Bar::GAP_MAX - Bar::GAP_MIN)).clamp(0.0, 1.0);
    let i_frac = ((cfg.bar.icon_size - Bar::ICON_SIZE_MIN) / (Bar::ICON_SIZE_MAX - Bar::ICON_SIZE_MIN)).clamp(0.0, 1.0);
    let bar_h = (22.0 + h_frac * 11.0).round();
    let bar_gap = (4.0 + g_frac * 8.5).round();
    let app_sz = (12.0 + i_frac * 5.0).min(bar_h - 8.0).max(10.0);
    let pill_r = bar_island_radius(&c, bar_h);
    let bar_y = match cfg.bar.edge {
        Edge::Bottom => card.bottom() - bar_h - 11.0,
        Edge::Top => card.y + 11.0,
    };

    // Resolve the actual visible islands from `cfg.bar.order` in the user's exact order!
    let active_act = st.activity_pill();
    let mut visible: Vec<Island> = cfg
        .bar
        .order
        .iter()
        .copied()
        .filter(|&isl| match isl {
            Island::Tray => !cfg.bar.tray_pins.is_empty(),
            Island::Activity => active_act.is_some(),
            _ => true,
        })
        .collect();
    if visible.is_empty() {
        visible.push(Island::Apps);
    }

    let now_time = st.clock(minutes(st.now));
    let today = Date::of(st.now);
    let short_day = format!("{} {}", weekday_short(today.weekday()).trim_end_matches('.'), today.d);
    let pill_is_music = cfg.home.media && st.track.is_some() && active_act != Some(ActivityPill::Media);
    let pill_text = if let Some(t) = st.track.as_ref().filter(|_| pill_is_music) {
        t.title.clone()
    } else {
        match cfg.bar.idle {
            PillIdle::Date => capital(&long_date(today)),
            PillIdle::Weather => st
                .current_weather
                .as_ref()
                .map(|w| degrees(st, w.temp_c))
                .or_else(|| st.weather.as_ref().map(|w| degrees(st, w.temp)))
                .unwrap_or_else(|| "21°".into()),
            PillIdle::DateWeather => {
                let deg = st
                    .current_weather
                    .as_ref()
                    .map(|w| degrees(st, w.temp_c))
                    .or_else(|| st.weather.as_ref().map(|w| degrees(st, w.temp)))
                    .unwrap_or_else(|| "21°".into());
                format!("{short_day}  {deg}")
            }
            PillIdle::Greeting => greeting(st),
            PillIdle::Nothing => String::new(),
        }
    };

    let tasks = st.tasks_on(ui.ctx.monitor);
    let app_count = if tasks.is_empty() { 5usize } else { tasks.len().clamp(1, 5) };
    let util_count = 1 + cfg.bar.show_search as usize + cfg.bar.show_switcher as usize + cfg.bar.show_clips as usize;
    let util_step = (app_sz + 4.5).clamp(15.0, 21.0);
    let app_step = (app_sz + 5.5).clamp(16.0, 22.0);
    let unread = st.visible_notif_count();
    let bat_pct = st.battery.as_ref().map_or(82u8, |b| b.percent);
    let bat_chg = st.battery.as_ref().is_some_and(|b| b.charging);

    // Measure natural widths of every enabled island so the live bar adapts cleanly to ANY combination.
    let mut widths: Vec<f32> = visible
        .iter()
        .map(|&isl| match isl {
            Island::Apps => 12.0 + util_count as f32 * util_step + 7.0 + app_count as f32 * app_step + 6.0,
            Island::Pill => {
                if pill_is_music {
                    (20.0 + ui.p.measure(&pill_text, 9.5, 600).min(82.0) + 26.0).clamp(84.0, 146.0)
                } else if cfg.bar.idle == PillIdle::Nothing {
                    bar_h + 6.0
                } else {
                    let extra = if matches!(cfg.bar.idle, PillIdle::Weather | PillIdle::DateWeather | PillIdle::Greeting) { 16.0 } else { 0.0 };
                    (18.0 + extra + ui.p.measure(&pill_text, 9.5, 600).min(104.0)).clamp(58.0, 134.0)
                }
            }
            Island::Activity => 78.0,
            Island::Clock => {
                let tw = ui.p.measure(&now_time, 10.0, 700) + ui.p.measure(&short_day, 8.8, 500) + 24.0;
                tw + if unread > 0 { 18.0 } else { 0.0 }
            }
            Island::Status => 100.0,
            Island::Memory | Island::Cpu | Island::Disk => 52.0,
            Island::Network => 58.0,
            Island::Ai => 44.0,
            Island::Github => 56.0,
            Island::ScreenTime => 52.0,
            Island::Wallpaper => 48.0,
            Island::Tray => 44.0,
            Island::ShowDesktop => bar_h,
        })
        .collect();

    let max_bar_w = (card.w - 24.0).max(200.0);
    let total_gaps = bar_gap * visible.len().saturating_sub(1) as f32;
    let raw_sum: f32 = widths.iter().sum::<f32>() + total_gaps;
    if raw_sum > max_bar_w {
        let scale = ((max_bar_w - total_gaps) / (raw_sum - total_gaps).max(1.0)).clamp(0.55, 1.0);
        for w in &mut widths {
            *w = (*w * scale).max(22.0);
        }
    }
    let total_w: f32 = widths.iter().sum::<f32>() + total_gaps;
    let mut x = card.cx() - total_w / 2.0;
    let mut status_r: Option<Rect> = None;

    let active_dot_col = match cfg.bar.indicator {
        Indicator::Accent => c.accent,
        Indicator::Blue => rgb(0x38bdf8),
        Indicator::White => c.text,
    };

    for (&isl, &w) in visible.iter().zip(widths.iter()) {
        let r = rect(x, bar_y, w, bar_h);
        x += w + bar_gap;
        ui.p.fill(r, pill_r, bar_fill);
        ui.p.stroke(r, pill_r, 0.9, bar_stroke);

        match isl {
            Island::Apps => {
                let mut cur = r.x + 6.0;
                let mark_s = (app_sz * 0.88).clamp(10.0, 15.0);
                let mark_r = rect(cur + (util_step - mark_s) / 2.0, r.cy() - mark_s / 2.0, mark_s, mark_s);
                ui.out.sprites.push(Sprite {
                    key: "livebar:start".into(),
                    r: mark_r,
                    draw: Drawn::Mark(cfg.bar.start_icon),
                    magnify: false,
                    delay_ms: 0,
                });
                cur += util_step;
                let util_icon = (app_sz * 0.80).clamp(9.5, 13.0);
                if cfg.bar.show_search {
                    ui.p.icon(g::SEARCH, rect(cur, r.y, util_step, r.h), util_icon, c.text.alpha(0.85));
                    cur += util_step;
                }
                if cfg.bar.show_switcher {
                    ui.p.icon(g::TASK_VIEW, rect(cur, r.y, util_step, r.h), util_icon, c.text.alpha(0.85));
                    cur += util_step;
                }
                if cfg.bar.show_clips {
                    ui.p.icon(g::CLIPBOARD, rect(cur, r.y, util_step, r.h), util_icon, c.text.alpha(0.85));
                    cur += util_step;
                }
                // Crisp vertical hairline divider between utilities and apps.
                ui.p.fill(rect(cur + 2.5, r.cy() - bar_h * 0.24, 1.0, bar_h * 0.48), 0.5, c.text.alpha(0.18));
                cur += 7.0;

                let step_fit = ((r.right() - 5.0 - cur) / app_count.max(1) as f32).min(app_step).max(10.0);
                let icon_draw = app_sz.min(step_fit - 2.5).max(9.0);
                let fallback_apps: [(Color, char); 5] = [
                    (rgb(0x38bdf8), g::GLOBE),
                    (rgb(0xfbbf24), g::FOLDER),
                    (rgb(0x64748b), g::TERMINAL),
                    (rgb(0x34d399), g::SPACE_MUSIC),
                    (rgb(0xa78bfa), g::MAIL),
                ];
                let mut active_cx = cur + step_fit * 0.5;
                for idx in 0..app_count {
                    let slot_cx = cur + idx as f32 * step_fit + step_fit / 2.0;
                    let ir = rect(slot_cx - icon_draw / 2.0, r.cy() - icon_draw / 2.0 - 1.2, icon_draw, icon_draw);
                    let real_task = tasks.get(idx);
                    let is_active = real_task.map_or(idx == 0, |t| t.windows.contains(&st.active));
                    if is_active {
                        active_cx = slot_cx;
                        ui.p.fill(
                            rect(slot_cx - (step_fit * 0.44), r.y + 2.5, step_fit * 0.88, r.h - 5.0),
                            (r.h * 0.28).clamp(4.0, 8.0),
                            if c.dark { Color::WHITE.alpha(0.11) } else { Color::BLACK.alpha(0.08) },
                        );
                    }
                    let real_bmp = real_task.and_then(|t| {
                        let k = cfg.bar.icons.get(&t.id).unwrap_or(&t.id);
                        st.icon(k)
                    });
                    if let Some(bmp) = real_bmp {
                        ui.out.sprites.push(Sprite {
                            key: format!("livebar:app:{idx}"),
                            r: ir,
                            draw: Drawn::Icon(bmp, 1.0),
                            magnify: false,
                            delay_ms: 0,
                        });
                    } else {
                        let (tile_col, gl) = fallback_apps[idx % fallback_apps.len()];
                        ui.p.fill(ir, (icon_draw * 0.28).clamp(2.5, 4.5), tile_col);
                        ui.p.icon(gl, ir, (icon_draw * 0.60).max(7.5), ink_on(tile_col));
                    }
                    if !is_active && real_task.is_none_or(|t| !t.windows.is_empty()) && idx < 3 {
                        ui.p.fill(rect(slot_cx - 1.5, r.bottom() - 3.6, 3.0, 1.8), 0.9, c.faint);
                    }
                }
                // GPU-gliding active app indicator pill.
                ui.out.sprites.push(Sprite {
                    key: "livebar:active_dot".into(),
                    r: rect(active_cx - 4.5, r.bottom() - 3.8, 9.0, 2.2),
                    draw: Drawn::Dot(active_dot_col),
                    magnify: false,
                    delay_ms: 0,
                });
            }
            Island::Pill => {
                if pill_is_music {
                    let art_s = (r.h - 8.0).clamp(13.0, 19.0);
                    let art_r = rect(r.x + 5.0, r.cy() - art_s / 2.0, art_s, art_s);
                    let mc = music_color(st);
                    if let Some((_, bmp, _)) = &st.cover {
                        ui.out.sprites.push(Sprite {
                            key: "livebar:pill_art".into(),
                            r: art_r,
                            draw: Drawn::Icon(bmp.clone(), 1.0),
                            magnify: false,
                            delay_ms: 0,
                        });
                    } else {
                        ui.p.fill(art_r, 4.5, mc.alpha(0.32));
                        ui.p.icon(g::SPACE_MUSIC, art_r, (art_s * 0.60).max(8.5), mc);
                    }
                    let eq_w = 18.0;
                    let text_r = rect(art_r.right() + 5.0, r.y, (r.right() - art_r.right() - eq_w - 11.0).max(0.0), r.h);
                    draw_fit(ui, &pill_text, text_r, 9.5, 700, c.text, Align::Left);
                    let eq_x = r.right() - eq_w - 6.0;
                    let playing = st.track.as_ref().is_some_and(|t| t.playing);
                    for i in 0..4usize {
                        let base = [0.48, 0.90, 0.64, 0.78][i];
                        let raw = st.levels.get(i).copied().unwrap_or(0.0);
                        let lvl = if !playing { 0.24 } else if raw > 0.04 { raw.max(0.28) } else { base };
                        let bh = (r.h * 0.52 * lvl).clamp(3.5, r.h - 7.0);
                        ui.out.sprites.push(Sprite {
                            key: format!("livebar:eq:{i}"),
                            r: rect(eq_x + i as f32 * 4.0, r.cy() - bh / 2.0, 2.2, bh),
                            draw: Drawn::Dot(mc),
                            magnify: false,
                            delay_ms: 0,
                        });
                    }
                } else {
                    match cfg.bar.idle {
                        PillIdle::Nothing => {
                            ui.p.icon(g::HOME, r, 11.5, c.dim);
                        }
                        PillIdle::Weather => {
                            let sky = st
                                .current_weather
                                .as_ref()
                                .map(|w| sky_glyph(w.sky, w.day))
                                .or_else(|| st.weather.as_ref().map(|w| sky_glyph(w.sky, w.day)))
                                .unwrap_or(g::SKY_PARTLY);
                            let mut q = r.inset(8.0, 0.0);
                            ui.p.icon(sky, q.cut_left(13.0), 11.0, c.accent);
                            q.cut_left(3.0);
                            draw_fit(ui, &pill_text, q, 9.5, 700, c.text, Align::Left);
                        }
                        PillIdle::Greeting => {
                            let mut q = r.inset(9.0, 0.0);
                            let dot_r = q.cut_left(6.0);
                            ui.p.circle(dot_r.cx(), dot_r.cy(), 2.5, c.accent);
                            q.cut_left(4.0);
                            draw_fit(ui, &pill_text, q, 9.2, 600, c.text, Align::Left);
                        }
                        PillIdle::Date | PillIdle::DateWeather => {
                            draw_fit(ui, &pill_text, r.inset(8.0, 0.0), 9.4, 600, c.text, Align::Center);
                        }
                    }
                }
            }
            Island::Activity => {
                let col = match active_act {
                    Some(ActivityPill::Recording) => rgb(0xe5534b),
                    Some(ActivityPill::Call) => c.good,
                    _ => music_color(st),
                };
                ui.out.sprites.push(Sprite {
                    key: "livebar:act_dot".into(),
                    r: rect(r.x + 8.0, r.cy() - 3.5, 7.0, 7.0),
                    draw: Drawn::PulseDot { col },
                    magnify: false,
                    delay_ms: 0,
                });
                let lbl = st
                    .active_live()
                    .map(|l| l.info.app.as_str())
                    .or_else(|| st.track.as_ref().map(|t| t.title.as_str()))
                    .unwrap_or("Live");
                draw_fit(ui, lbl, rect(r.x + 19.0, r.y, (r.w - 25.0).max(0.0), r.h), 9.0, 600, c.text, Align::Left);
            }
            Island::Clock => {
                let mut q = r.inset(8.0, 0.0);
                if unread > 0 {
                    let b_txt = if unread > 99 { "99+".to_string() } else { unread.to_string() };
                    let bh = (r.h - 11.0).clamp(12.0, 15.0);
                    let bw = (ui.p.measure(&b_txt, 8.2, 700) + 7.0).max(bh);
                    let br = q.cut_right(bw).center(bw, bh);
                    ui.out.sprites.push(Sprite {
                        key: "livebar:badge".into(),
                        r: br,
                        draw: Drawn::BadgePill { text: b_txt, bg: c.accent, fg: c.on_accent },
                        magnify: false,
                        delay_ms: 0,
                    });
                    q.cut_right(4.0);
                }
                let tw = (ui.p.measure(&now_time, 9.8, 700) + 3.0).min(q.w);
                draw_fit(ui, &now_time, q.cut_left(tw), 9.8, 700, c.text, Align::Left);
                if q.w > 22.0 {
                    q.cut_left(3.0);
                    draw_fit(ui, &short_day, q, 8.6, 500, c.dim, Align::Left);
                }
            }
            Island::Status => {
                status_r = Some(r);
                let mut q = r.inset(6.0, 0.0);
                ui.p.icon(g::UP, q.cut_left(12.0), 9.5, c.dim);
                q.cut_left(3.0);
                let net_g = if st.net.name.is_empty() { g::WIFI[4] } else { net_glyph(st) };
                ui.p.icon(net_g, q.cut_left(13.0), 10.5, c.text);
                q.cut_left(4.0);
                ui.p.icon(volume_glyph(st), q.cut_left(13.0), 10.5, c.text);
                q.cut_left(5.0);
                let bat_r = q.cut_left(19.0).center(19.0, 9.5);
                draw_mini_battery(ui, bat_r, bat_pct, bat_chg);
                if q.w > 13.0 {
                    q.cut_left(3.0);
                    let p_txt = format!("{bat_pct}");
                    draw_fit(ui, &p_txt, q, 9.2, 700, if bat_chg { c.good } else { c.text }, Align::Left);
                }
            }
            Island::Memory => {
                let v = if st.stats.mem_total > 0 { st.stats.mem_used as f32 / st.stats.mem_total as f32 } else { 0.48 };
                ui.p.ring(r.x + 12.0, r.cy(), 5.5, 1.6, v, c.accent, c.track);
                draw_fit(ui, &format!("{}%", (v * 100.0).round() as u32), rect(r.x + 21.0, r.y, (r.w - 25.0).max(0.0), r.h), 8.8, 600, c.text, Align::Left);
            }
            Island::Cpu => {
                let v = st.stats.cpu.clamp(0.08, 1.0);
                ui.p.icon(g::CPU, rect(r.x + 5.0, r.y, 13.0, r.h), 10.0, c.dim);
                draw_fit(ui, &format!("{}%", (v * 100.0).round() as u32), rect(r.x + 20.0, r.y, (r.w - 24.0).max(0.0), r.h), 8.8, 600, c.text, Align::Left);
            }
            Island::Disk => {
                ui.p.icon(g::DISK, rect(r.x + 5.0, r.y, 13.0, r.h), 10.0, c.dim);
                draw_fit(ui, "SSD", rect(r.x + 20.0, r.y, (r.w - 24.0).max(0.0), r.h), 8.5, 600, c.text, Align::Left);
            }
            Island::Network => {
                ui.p.icon(g::DOWN, rect(r.x + 6.0, r.y, 10.0, r.h), 8.5, c.accent);
                ui.p.icon(g::UP, rect(r.x + 17.0, r.y, 10.0, r.h), 8.5, c.good);
                draw_fit(ui, "Mb", rect(r.x + 28.0, r.y, (r.w - 32.0).max(0.0), r.h), 8.5, 600, c.dim, Align::Left);
            }
            Island::Ai => {
                if st.ai_status.any_working {
                    ui.out.sprites.push(Sprite {
                        key: "livebar:ai_dot".into(),
                        r: rect(r.x + 6.0, r.cy() - 3.0, 6.0, 6.0),
                        draw: Drawn::PulseDot { col: c.accent },
                        magnify: false,
                        delay_ms: 0,
                    });
                    ui.p.ring(r.x + 20.0, r.cy(), 5.0, 1.6, 0.72, c.accent, c.track);
                    ui.p.icon(g::SPARKLE, rect(r.x + 28.0, r.y, 12.0, r.h), 9.5, c.accent);
                } else {
                    ui.p.ring(r.x + 13.0, r.cy(), 5.5, 1.6, 0.72, c.accent, c.track);
                    ui.p.icon(g::SPARKLE, rect(r.x + 22.0, r.y, 13.0, r.h), 10.0, c.text);
                }
            }
            Island::Github => {
                ui.p.icon(g::CODE, rect(r.x + 6.0, r.y, 12.0, r.h), 9.5, c.dim);
                for i in 0..4usize {
                    let a = [0.22, 0.48, 0.78, 1.0][i];
                    ui.p.fill(rect(r.x + 21.0 + i as f32 * 7.5, r.cy() - 3.0, 5.5, 6.0), 1.5, c.accent.alpha(a));
                }
            }
            Island::ScreenTime => {
                ui.p.icon(g::CLOCK, rect(r.x + 6.0, r.y, 12.0, r.h), 9.5, c.accent);
                draw_fit(ui, "2h", rect(r.x + 20.0, r.y, (r.w - 24.0).max(0.0), r.h), 8.8, 600, c.text, Align::Left);
            }
            Island::Wallpaper => {
                let th = r.inset(4.0, 4.0);
                if let Some(b) = &st.wallpaper {
                    ui.p.image(b, th, th.h / 2.0, 1.0);
                } else {
                    ui.p.fill_gradient(th, th.h / 2.0, &[(0.0, c.accent), (1.0, c.solid)], true);
                }
            }
            Island::Tray => {
                for i in 0..3usize {
                    ui.p.circle(r.x + 11.0 + i as f32 * 11.0, r.cy(), 3.2, c.dim.alpha(0.75));
                }
            }
            Island::ShowDesktop => {
                ui.p.icon(g::SCREEN, r, 11.0, c.text);
            }
        }
    }

    // Miniature LIVE Quick Settings panel anchored right above (or below if Top) the Status island on `Look`.
    if show_quick {
        let qs_w = 178.0;
        let qs_h = 116.0;
        let qs_x = status_r
            .map_or(card.right() - qs_w - 16.0, |sr| (sr.right() - qs_w).clamp(card.x + 14.0, card.right() - qs_w - 14.0));
        let qs_y = match cfg.bar.edge {
            Edge::Bottom => (bar_y - qs_h - 10.0).max(card.y + 10.0),
            Edge::Top => (bar_y + bar_h + 10.0).min(card.bottom() - qs_h - 10.0),
        };
        let mini = rect(qs_x, qs_y, qs_w, qs_h);
        let qs_rad = c.panel_radius.clamp(10.0, 16.0);
        ui.p.fill(mini, qs_rad, bar_fill);
        ui.p.stroke(mini, qs_rad, 1.0, bar_stroke);

        let mut mp = mini.inset(9.0, 8.0);
        // Header: live battery % + capsule on left, live theme pill on right.
        let mut hdr = mp.cut_top(14.0);
        let br = hdr.cut_left(17.0).center(17.0, 8.5);
        draw_mini_battery(ui, br, bat_pct, bat_chg);
        hdr.cut_left(4.0);
        draw_fit(ui, &format!("{bat_pct}%"), hdr.cut_left(34.0), 8.5, 700, c.text, Align::Left);
        ui.p.icon(g::SETTINGS, hdr.cut_right(12.0), 9.5, c.dim);
        mp.cut_top(6.0);

        // 2×2 real miniature Quick Settings tiles with Coolicons.
        let tile_r = c.control_radius.clamp(6.0, 9.0);
        let wifi_on = st.net.online || !st.net.name.is_empty() || cfg.bar.edge == Edge::Bottom;
        let wifi_lbl = if st.net.name.is_empty() { "Wi-Fi" } else { &st.net.name };
        let bt_on = st.net.bluetooth.unwrap_or(false);
        let dnd_on = cfg.alerts.do_not_disturb;
        let row1 = mp.cut_top(23.0).columns(2, 5.0);
        mp.cut_top(5.0);
        let row2 = mp.cut_top(23.0).columns(2, 5.0);
        let tiles: [(Rect, char, &str, bool); 4] = [
            (row1[0], g::WIFI[4], wifi_lbl, wifi_on),
            (row1[1], g::BLUETOOTH, "Bluetooth", bt_on),
            (row2[0], g::MOON, tr("Dark"), c.dark),
            (row2[1], g::FOCUS, tr("Focus"), dnd_on),
        ];
        for (tr_rect, gl, lbl, on) in tiles {
            ui.p.fill(tr_rect, tile_r, if on { c.accent } else { c.card });
            let fg = if on { c.on_accent } else { c.text };
            ui.p.icon(gl, rect(tr_rect.x + 4.0, tr_rect.y, 14.0, tr_rect.h), 10.0, fg);
            draw_fit(ui, lbl, rect(tr_rect.x + 19.0, tr_rect.y, (tr_rect.w - 22.0).max(0.0), tr_rect.h), 8.2, 600, fg, Align::Left);
        }
        mp.cut_top(7.0);

        // Live Volume & Brightness miniature sliders matching the real crisp white/obsidian capsule sliders.
        let vol_v = if st.sound.muted { 0.08 } else { st.sound.volume.clamp(0.14, 1.0) };
        let bri_v = st.brightness_level().unwrap_or(0.74).clamp(0.14, 1.0);
        let sl_fill = if c.dark { Color::WHITE } else { rgb(0x141418) };
        let sl1 = mp.cut_top(10.0);
        mp.cut_top(5.0);
        let sl2 = mp.cut_top(10.0);
        for (key, sr, gl, val) in [("liveqs:vol", sl1, volume_glyph(st), vol_v), ("liveqs:bri", sl2, g::SUN, bri_v)] {
            ui.p.icon(gl, rect(sr.x, sr.y - 1.0, 12.0, sr.h + 2.0), 9.5, c.dim);
            let trk = rect(sr.x + 15.0, sr.cy() - 3.5, (sr.w - 15.0).max(20.0), 7.0);
            ui.p.fill(trk, 3.5, c.track);
            let fw = (trk.w * val).clamp(7.0, trk.w);
            ui.out.sprites.push(Sprite {
                key: key.into(),
                r: rect(trk.x, trk.y, fw, trk.h),
                draw: Drawn::Dot(sl_fill),
                magnify: false,
                delay_ms: 0,
            });
        }
    }
}

/// Live compact Bar Music Pill preview inside `Settings -> Music -> In the bar`.
/// Smoothly morphs between the live Music pill (album cover + title/artist + animated waveform)
/// and the resting Date pill when toggling `Music` or `Colour from the album cover`.
fn live_music_bar_preview(l: &mut List) {
    if !l.query.is_empty() {
        return;
    }
    let card = l.a.cut_top(86.0).inset(0.0, 4.0);
    if l.dry {
        return;
    }
    let ui = &mut *l.ui;
    let (st, c) = (ui.st, ui.c);
    let rad = 16.0;
    draw_desktop_backdrop(ui, card, rad);

    let (bar_fill, bar_stroke) = bar_surface_colors(ui);
    let pill_h = 38.0;
    let pill_r = bar_island_radius(&c, pill_h);
    let show_music = st.cfg.home.media;
    let mc = music_color(st);
    let (title, artist, playing) = live_music_meta(st);

    if show_music {
        let pill_w = 276.0_f32.min(card.w - 32.0);
        let r = card.center(pill_w, pill_h);
        ui.p.fill(r, pill_r, bar_fill);
        ui.p.stroke(r, pill_r, 1.0, bar_stroke);

        let art = rect(r.x + 6.0, r.cy() - 13.0, 26.0, 26.0);
        draw_mini_album_art(ui, art, 7.0, mc, true);

        let eq_x = r.right() - 32.0;
        let text_w = (eq_x - art.right() - 16.0).max(20.0);
        draw_fit(ui, &title, rect(art.right() + 9.0, r.y + 5.0, text_w, 15.0), 11.5, 700, c.text, Align::Left);
        draw_fit(ui, &artist, rect(art.right() + 9.0, r.y + 20.0, text_w, 13.0), 10.0, 500, c.dim, Align::Left);

        for i in 0..5usize {
            let base = [0.46, 0.92, 0.66, 0.96, 0.54][i];
            let raw = st.levels.get(i).copied().unwrap_or(0.0);
            let lvl = if !playing { 0.24 } else if raw > 0.04 { raw.max(0.24) } else { base };
            let bh = (20.0 * lvl).clamp(4.0, 20.0);
            ui.out.sprites.push(Sprite {
                key: format!("livemusic:bar_eq:{i}"),
                r: rect(eq_x + i as f32 * 4.5, r.cy() - bh / 2.0, 2.5, bh),
                draw: Drawn::Dot(mc),
                magnify: false,
                delay_ms: 0,
            });
        }
    } else {
        let date_str = capital(&long_date(Date::of(st.now)));
        let pill_w = (ui.p.measure(&date_str, 12.0, 700) + 40.0).clamp(136.0, card.w - 40.0);
        let r = card.center(pill_w, pill_h);
        ui.p.fill(r, pill_r, bar_fill);
        ui.p.stroke(r, pill_r, 1.0, bar_stroke);
        draw_fit(ui, &date_str, r.inset(14.0, 0.0), 12.0, 700, c.text, Align::Center);
    }
}

/// Interactive 9-Theme Studio card (`Monochrome`, `Pure black`, `Ocean`, `Sunset`, `Silk`, `Aurora`,
/// `Forest`, `Pebbles`, `Ember`) applying globally by default via `Act::SetThemeGlobal`.
fn theme_studio(l: &mut List) {
    if !l.matches(tr("Themes"), "Themes Monochrome pure white black ocean sunset silk aurora forest pebbles ember color theme everywhere") {
        return;
    }
    let card = l.a.cut_top(382.0).inset(0.0, 4.0);
    if l.dry {
        return;
    }
    let c = l.ui.c;
    let target = l.ui.st.theme_target;
    let rad = c.card_radius.min(ROW_RADIUS + 3.0);
    l.ui.p.fill(card, rad, c.card);
    if c.pack == lumo_core::color::Pack::Ink {
        l.ui.p.stroke(card, rad, 1.0, c.line);
    }

    let mut inner = card.inset(ROW_PAD, 14.0);
    let mut head = inner.cut_top(24.0);
    if target != ThemePart::Everywhere && l.ui.st.cfg.look.part_themes.contains_key(&target) {
        let reset_lbl = tr("Reset to everywhere");
        let rw = l.ui.p.measure(reset_lbl, 11.5, 700) + 20.0;
        let rb = head.cut_right(rw);
        l.ui.p.fill(rb, 12.0, c.track);
        l.ui.center(reset_lbl, rb, 11.5, 700, c.text);
        l.ui.spot(rb, reset_lbl, 12.0, Act::ResetPartTheme(target));
    }
    l.ui.text(tr("Apply theme to"), head, 14.0, 700, c.text);
    inner.cut_top(6.0);

    let scope_bar = inner.cut_top(32.0);
    l.ui.p.fill(scope_bar, 11.0, c.well);
    for (&part, cell) in ThemePart::ALL.iter().zip(scope_bar.inset(3.0, 3.0).columns(ThemePart::ALL.len(), 3.0)) {
        let on = part == target;
        let has_override = part != ThemePart::Everywhere && l.ui.st.cfg.look.part_themes.contains_key(&part);
        if on {
            l.ui.p.fill(cell, 8.5, c.accent);
        }
        l.ui.center(
            if part == ThemePart::Everywhere { tr("Everywhere") } else { tr(super::quick::part_label(part)) },
            cell,
            11.2,
            if on { 700 } else { 600 },
            if on { c.on_accent } else { c.dim },
        );
        if has_override && !on {
            l.ui.p.circle(cell.right() - 6.0, cell.y + 6.0, 2.6, l.ui.st.cfg.look.theme_for(part).accent(c.dark));
        }
        l.ui.spot(cell, tr(super::quick::part_label(part)), 8.5, Act::ThemeTarget(part)).role = Role::Radio(on);
    }
    inner.cut_top(12.0);

    super::quick::draw_theme_cards(l.ui, inner, target, c.dark);
}

/// 15-panel icon picker + 4-column visual Panel Style cards (`Settings -> Panels`).
fn panels_gallery(l: &mut List) {
    if !l.matches(tr("Panels"), "Panels Settings wifi sound energy day code music start search clock calendar reminders notes call spaces original pebbles graphite ink glow poster workshop columns") {
        return;
    }
    let picker_card = l.a.cut_top(108.0).inset(0.0, 4.0);
    l.a.cut_top(10.0);
    let styles_box = l.a.cut_top(364.0);
    if l.dry {
        return;
    }
    let (st, c) = (l.ui.st, l.ui.c);
    let picked = st.settings_panel_pick.as_str();

    // 15-panel selector bar in 2 clean rows (8 + 7).
    l.ui.card(picker_card);
    let mut pi = picker_card.inset(10.0, 8.0);
    let row1: [(&str, char, &str); 8] = [
        ("settings", g::SETTINGS, tr("Quick")),
        ("wifi", g::WIFI[4], "Wi-Fi"),
        ("sound", g::VOLUME[3], tr("Sound")),
        ("energy", g::POWER_BATTERY, tr("Power")),
        ("day", g::HOME, tr("Home")),
        ("code", g::KEY, tr("Code")),
        ("music", g::SPACE_MUSIC, tr("Music")),
        ("start", g::APPS, tr("Start")),
    ];
    let row2: [(&str, char, &str); 7] = [
        ("search", g::SEARCH, tr("Search")),
        ("clock", g::CLOCK, tr("Clock")),
        ("calendar", g::CALENDAR, tr("Calendar")),
        ("reminders", g::TODO, tr("Reminders")),
        ("notes", g::NOTES, tr("Notes")),
        ("call", g::PHONE, tr("Call")),
        ("spaces", g::SPACES, tr("Spaces")),
    ];
    let r1 = pi.cut_top(42.0);
    pi.cut_top(4.0);
    let r2 = pi.cut_top(42.0);
    for (items, area) in [(&row1[..], r1), (&row2[..], r2)] {
        for ((key, gl, lbl), cell) in items.iter().zip(area.columns(items.len(), 4.0)) {
            let on = picked == *key;
            if on {
                l.ui.p.fill(cell, 10.0, c.raised);
                l.ui.p.stroke(cell, 10.0, 1.2, c.accent.alpha(0.60));
            }
            l.ui.p.icon(*gl, rect(cell.x, cell.y + 4.0, cell.w, 18.0), 15.0, if on { c.accent } else { c.dim });
            l.ui.center(lbl, rect(cell.x + 1.0, cell.bottom() - 16.0, cell.w - 2.0, 14.0), 9.8, if on { 700 } else { 500 }, if on { c.text } else { c.dim });
            l.ui.spot(cell, lbl, 10.0, Act::SelectSettingsPanel((*key).to_string())).role = Role::Radio(on);
        }
    }

    // 4×2 Visual Panel Style cards.
    let active_style = st.cfg.look.panel_style_for(picked);
    let mut sb = styles_box;
    for (ri, chunk) in PanelStyle::ALL.chunks(4).enumerate() {
        let row = sb.cut_top(176.0);
        if ri == 0 {
            sb.cut_top(12.0);
        }
        for (&style, cell) in chunk.iter().zip(row.columns(4, 10.0)) {
            let on = style == active_style;
            let rad = 16.0;
            l.ui.p.fill(cell, rad, c.card);
            l.ui.p.stroke(cell, rad, if on { 2.0 } else { 1.0 }, if on { c.accent } else { c.line });
            let preview = rect(cell.x + 10.0, cell.y + 10.0, cell.w - 20.0, cell.h - 38.0);
            draw_panel_style_thumb(l.ui, preview, style);
            l.ui.center(tr(style.label()), rect(cell.x + 4.0, cell.bottom() - 24.0, cell.w - 8.0, 18.0), 12.0, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
            l.ui.spot(cell, tr(style.label()), rad, Act::SetPanelStyle(picked.to_string(), style)).role = Role::Radio(on);
        }
    }
}

fn draw_panel_style_thumb(ui: &Ui, r: Rect, style: PanelStyle) {
    let (st, c) = (ui.st, ui.c);
    let bat_pct = st.battery.as_ref().map_or(84u8, |b| b.percent);
    let bat_chg = st.battery.as_ref().is_some_and(|b| b.charging);
    let vol = if st.sound.muted { 0.1 } else { st.sound.volume.clamp(0.18, 1.0) };
    let bri = st.brightness_level().unwrap_or(0.76).clamp(0.18, 1.0);
    let ssid = if st.net.name.is_empty() { "Wi-Fi" } else { &st.net.name };

    let bg = if c.dark { rgb(0x0b0b0f) } else { c.well };
    let card = if c.dark { Color::WHITE.alpha(0.09) } else { Color::BLACK.alpha(0.07) };
    let dim_line = if c.dark { Color::WHITE.alpha(0.16) } else { Color::BLACK.alpha(0.12) };
    let shell_rad = match style {
        PanelStyle::Pebbles => 16.0,
        PanelStyle::Graphite | PanelStyle::Workshop => 8.0,
        PanelStyle::Poster => 10.0,
        _ => 13.0,
    };
    ui.p.fill(r, shell_rad, bg);
    ui.p.stroke(r, shell_rad, 0.8, dim_line);
    let mut a = r.inset(8.0, 7.0);

    match style {
        PanelStyle::Original => {
            // Live battery header + 4 quick icon pills + 2 crisp capsule sliders + bottom action row.
            let mut top = a.cut_top(13.0);
            draw_mini_battery(ui, top.cut_left(15.0).center(15.0, 7.5), bat_pct, bat_chg);
            top.cut_left(3.0);
            draw_fit(ui, &format!("{bat_pct}%"), top.cut_left(32.0), 8.2, 700, c.text, Align::Left);
            ui.p.icon(g::SETTINGS, top.cut_right(11.0), 8.5, c.dim);
            a.cut_top(6.0);

            let row = a.cut_top(22.0).columns(4, 3.5);
            for (i, (cell, gl)) in row.into_iter().zip([g::WIFI[4], g::BLUETOOTH, g::MOON, g::FOCUS]).enumerate() {
                let on = i == 0 || (i == 2 && c.dark);
                ui.p.fill(cell, 7.0, if on { c.accent } else { card });
                ui.p.icon(gl, cell, 9.5, if on { c.on_accent } else { c.dim });
            }
            a.cut_top(7.0);

            for (gl, val) in [(volume_glyph(st), vol), (g::SUN, bri)] {
                let s = a.cut_top(13.0);
                ui.p.fill(s, 6.5, card);
                let fw = (s.w * val).clamp(13.0, s.w);
                ui.p.fill(rect(s.x, s.y, fw, s.h), 6.5, c.accent);
                ui.p.icon(gl, rect(s.x + 2.0, s.y, 11.0, s.h), 8.0, c.on_accent);
                a.cut_top(5.0);
            }
            let bot = a.cut_top(16.0).columns(2, 4.0);
            ui.p.fill(bot[0], 6.0, card);
            ui.p.icon(g::SNIP, rect(bot[0].x + 3.0, bot[0].y, 11.0, bot[0].h), 8.5, c.dim);
            draw_fit(ui, tr("Screenshot"), rect(bot[0].x + 15.0, bot[0].y, bot[0].w - 17.0, bot[0].h), 7.8, 600, c.dim, Align::Left);
            ui.p.fill(bot[1], 6.0, card);
            ui.p.icon(g::LOCK, rect(bot[1].x + 3.0, bot[1].y, 11.0, bot[1].h), 8.5, c.dim);
            draw_fit(ui, tr("Lock"), rect(bot[1].x + 15.0, bot[1].y, bot[1].w - 17.0, bot[1].h), 7.8, 600, c.dim, Align::Left);
        }
        PanelStyle::Pebbles => {
            // Organic soft rounded pastel pebbles with live vertical volume/brightness pills + circular controls.
            let top = a.cut_top(26.0).columns(2, 5.0);
            ui.p.fill(top[0], 11.0, c.accent);
            ui.p.icon(g::WIFI[4], rect(top[0].x + 3.0, top[0].y, 13.0, top[0].h), 9.5, c.on_accent);
            draw_fit(ui, ssid, rect(top[0].x + 16.0, top[0].y, top[0].w - 18.0, top[0].h), 7.8, 700, c.on_accent, Align::Left);
            let lav = rgb(0x8b5cf6);
            ui.p.fill(top[1], 11.0, lav);
            ui.p.icon(g::BLUETOOTH, rect(top[1].x + 4.0, top[1].y, 14.0, top[1].h), 10.0, Color::WHITE);
            draw_fit(ui, "BT", rect(top[1].x + 19.0, top[1].y, top[1].w - 22.0, top[1].h), 8.0, 700, Color::WHITE, Align::Left);
            a.cut_top(6.0);

            let bot = a.cut_top(66.0).columns(3, 5.0);
            // Vertical volume & brightness capsule bars + circular night/focus cluster.
            for (cell, gl, v, col) in [(bot[0], volume_glyph(st), vol, c.accent), (bot[1], g::SUN, bri, rgb(0xfbbf24))] {
                ui.p.fill(cell, 11.0, card);
                let fh = (cell.h * v).clamp(16.0, cell.h);
                ui.p.fill(rect(cell.x, cell.bottom() - fh, cell.w, fh), 11.0, col);
                ui.p.icon(gl, rect(cell.x, cell.bottom() - 18.0, cell.w, 16.0), 9.5, ink_on(col));
            }
            let c1 = rect(bot[2].cx() - 13.0, bot[2].y + 2.0, 26.0, 26.0);
            let c2 = rect(bot[2].cx() - 13.0, bot[2].bottom() - 28.0, 26.0, 26.0);
            ui.p.circle(c1.cx(), c1.cy(), 13.0, card);
            ui.p.icon(g::MOON, c1, 10.0, c.text);
            ui.p.circle(c2.cx(), c2.cy(), 13.0, card);
            ui.p.icon(g::FOCUS, c2, 10.0, c.dim);
        }
        PanelStyle::Graphite => {
            // Precision dark hardware-console aesthetic with segmented LED bars & telemetry readouts.
            let lime = rgb(0xc5f842);
            let mut hdr = a.cut_top(12.0);
            draw_fit(ui, &format!("BAT {bat_pct}%"), hdr.cut_left(52.0), 7.8, 700, lime, Align::Left);
            draw_fit(ui, "SYS", hdr.cut_right(26.0), 7.5, 600, c.dim, Align::Right);
            a.cut_top(5.0);
            for (gl, val) in [(volume_glyph(st), vol), (g::SUN, bri)] {
                let mut row = a.cut_top(14.0);
                ui.p.icon(gl, row.cut_left(13.0), 9.0, c.dim);
                row.cut_left(3.0);
                let segs = 12usize;
                let lit = (val * segs as f32).round() as usize;
                let sw = ((row.w - 11.0 * 1.8) / segs as f32).max(2.0);
                for i in 0..segs {
                    ui.p.fill(rect(row.x + i as f32 * (sw + 1.8), row.y + 1.5, sw, row.h - 3.0), 1.2, if i < lit { lime } else { card });
                }
                a.cut_top(5.0);
            }
            let r1 = a.cut_top(20.0).columns(3, 3.5);
            for (i, (cell, gl)) in r1.into_iter().zip([g::WIFI[4], g::BLUETOOTH, g::MOON]).enumerate() {
                ui.p.fill(cell, 4.0, card);
                if i == 0 {
                    ui.p.stroke(cell, 4.0, 0.9, lime.alpha(0.75));
                }
                ui.p.icon(gl, cell, 9.5, if i == 0 { lime } else { c.dim });
            }
            a.cut_top(4.0);
            let r2 = a.cut_top(18.0).columns(2, 3.5);
            for (cell, gl) in r2.into_iter().zip([g::SNIP, g::LOCK]) {
                ui.p.fill(cell, 4.0, card);
                ui.p.icon(gl, cell, 9.0, c.dim);
            }
        }
        PanelStyle::Ink => {
            // Editorial typographic monochrome minimalism with ultra-clean hairline controls.
            let mut hdr = a.cut_top(26.0);
            draw_fit(ui, &format!("{bat_pct}%"), hdr.cut_left(58.0), 18.0, 300, c.text, Align::Left);
            ui.p.icon(g::WIFI[4], hdr.cut_right(14.0), 10.0, c.text);
            ui.p.fill(a.cut_top(1.0), 0.5, dim_line);
            a.cut_top(7.0);
            for (lbl, val) in [(tr("Sound"), vol), (tr("Light"), bri)] {
                let mut row = a.cut_top(15.0);
                draw_fit(ui, lbl, row.cut_left(38.0), 8.0, 500, c.dim, Align::Left);
                let line = rect(row.x + 2.0, row.cy() - 1.0, (row.w - 4.0).max(16.0), 2.0);
                ui.p.fill(line, 1.0, dim_line);
                ui.p.fill(rect(line.x, line.y, line.w * val, 2.0), 1.0, c.text);
                ui.p.circle(line.x + line.w * val, line.cy(), 3.0, c.text);
                a.cut_top(5.0);
            }
            a.cut_top(2.0);
            let keys = a.cut_top(20.0).columns(4, 3.0);
            for (i, (cell, gl)) in keys.into_iter().zip([g::WIFI[4], g::BLUETOOTH, g::MOON, g::LOCK]).enumerate() {
                ui.p.stroke(cell, 4.0, 0.8, if i == 0 { c.text } else { dim_line });
                ui.p.icon(gl, cell, 9.0, if i == 0 { c.text } else { c.dim });
            }
        }
        PanelStyle::Glow => {
            // Luminous dual radial dials for Volume & Brightness + soft neon quick tiles below.
            let dials = a.cut_top(52.0).columns(2, 6.0);
            let purple = rgb(0xa78bfa);
            for (cell, v, col, gl) in [(dials[0], vol, c.accent, volume_glyph(st)), (dials[1], bri, purple, g::SUN)] {
                ui.p.circle(cell.cx(), cell.cy(), 20.0, col.alpha(0.10));
                ui.p.ring(cell.cx(), cell.cy(), 17.0, 3.0, v, col, card);
                ui.p.icon(gl, cell, 10.5, c.text);
            }
            a.cut_top(6.0);
            let row = a.cut_top(20.0).columns(3, 4.0);
            for (i, (cell, gl)) in row.into_iter().zip([g::WIFI[4], g::BLUETOOTH, g::MOON]).enumerate() {
                ui.p.fill(cell, 7.0, if i == 0 { c.accent.alpha(0.28) } else { card });
                if i == 0 {
                    ui.p.stroke(cell, 7.0, 0.9, c.accent.alpha(0.70));
                }
                ui.p.icon(gl, cell, 9.5, if i == 0 { c.accent } else { c.dim });
            }
            a.cut_top(4.0);
            draw_fit(ui, &format!("{bat_pct}% · {ssid}"), a.cut_top(13.0), 8.0, 600, c.dim, Align::Center);
        }
        PanelStyle::Poster => {
            // High-impact bold editorial colour-block bars with dark kinetic ink.
            let yellow = rgb(0xfacc15);
            let b1 = a.cut_top(28.0);
            ui.p.fill(b1, 7.0, card);
            ui.p.fill(rect(b1.x, b1.y, (b1.w * vol).clamp(24.0, b1.w), b1.h), 7.0, yellow);
            ui.p.icon(volume_glyph(st), rect(b1.x + 5.0, b1.y, 14.0, b1.h), 10.0, ink_on(yellow));
            draw_fit(ui, &format!("{}%", (vol * 100.0).round() as u32), rect(b1.right() - 32.0, b1.y, 26.0, b1.h), 9.0, 800, c.text, Align::Right);
            a.cut_top(5.0);

            let b2 = a.cut_top(28.0);
            ui.p.fill(b2, 7.0, card);
            ui.p.fill(rect(b2.x, b2.y, (b2.w * bri).clamp(24.0, b2.w), b2.h), 7.0, c.accent);
            ui.p.icon(g::SUN, rect(b2.x + 5.0, b2.y, 14.0, b2.h), 10.0, c.on_accent);
            draw_fit(ui, &format!("{}%", (bri * 100.0).round() as u32), rect(b2.right() - 32.0, b2.y, 26.0, b2.h), 9.0, 800, c.text, Align::Right);
            a.cut_top(6.0);

            let row = a.cut_top(24.0).columns(3, 4.0);
            for (i, (cell, gl)) in row.into_iter().zip([g::WIFI[4], g::MOON, g::LOCK]).enumerate() {
                ui.p.fill(cell, 6.0, if i == 0 { c.text } else { card });
                ui.p.icon(gl, cell, 10.0, if i == 0 { ink_on(c.text) } else { c.dim });
            }
        }
        PanelStyle::Workshop => {
            // Utilitarian framed modules with crisp borders and clear power/network status cells.
            let cols = a.cut_top(42.0).columns(2, 5.0);
            ui.p.fill(cols[0], 5.0, card);
            ui.p.stroke(cols[0], 5.0, 1.0, c.accent.alpha(0.65));
            ui.p.icon(g::WIFI[4], rect(cols[0].x, cols[0].y + 4.0, cols[0].w, 16.0), 11.0, c.accent);
            draw_fit(ui, ssid, rect(cols[0].x + 3.0, cols[0].bottom() - 15.0, cols[0].w - 6.0, 12.0), 7.8, 600, c.text, Align::Center);

            ui.p.fill(cols[1], 5.0, card);
            ui.p.stroke(cols[1], 5.0, 0.8, dim_line);
            draw_mini_battery(ui, rect(cols[1].cx() - 9.0, cols[1].y + 7.0, 18.0, 9.0), bat_pct, bat_chg);
            draw_fit(ui, &format!("{bat_pct}%"), rect(cols[1].x + 3.0, cols[1].bottom() - 15.0, cols[1].w - 6.0, 12.0), 8.2, 700, c.text, Align::Center);
            a.cut_top(5.0);

            let mod2 = a.cut_top(44.0);
            ui.p.fill(mod2, 5.0, card);
            ui.p.stroke(mod2, 5.0, 0.8, dim_line);
            let mut m = mod2.inset(6.0, 6.0);
            for (gl, v) in [(volume_glyph(st), vol), (g::SUN, bri)] {
                let mut r = m.cut_top(13.0);
                ui.p.icon(gl, r.cut_left(12.0), 8.5, c.dim);
                r.cut_left(3.0);
                let trk = rect(r.x, r.cy() - 2.5, r.w, 5.0);
                ui.p.fill(trk, 2.0, dim_line);
                ui.p.fill(rect(trk.x, trk.y, trk.w * v, trk.h), 2.0, c.accent);
                m.cut_top(5.0);
            }
        }
        PanelStyle::Columns => {
            // Vertical 3-column studio mixer deck: Network column + Volume fader + Brightness fader.
            let cols = a.cut_top(92.0).columns(3, 5.0);
            // Column 1: stacked status tiles.
            let c0 = cols[0];
            let s1 = rect(c0.x, c0.y, c0.w, 28.0);
            let s2 = rect(c0.x, c0.y + 32.0, c0.w, 28.0);
            let s3 = rect(c0.x, c0.y + 64.0, c0.w, 28.0);
            ui.p.fill(s1, 7.0, c.accent);
            ui.p.icon(g::WIFI[4], s1, 10.5, c.on_accent);
            ui.p.fill(s2, 7.0, card);
            ui.p.icon(g::BLUETOOTH, s2, 10.5, c.dim);
            ui.p.fill(s3, 7.0, card);
            ui.p.icon(g::MOON, s3, 10.5, c.text);

            // Columns 2 & 3: vertical fader columns.
            for (cell, gl, v, col) in [(cols[1], volume_glyph(st), vol, c.accent), (cols[2], g::SUN, bri, rgb(0x38bdf8))] {
                ui.p.fill(cell, 8.0, card);
                let fh = (cell.h * v).clamp(20.0, cell.h);
                ui.p.fill(rect(cell.x, cell.bottom() - fh, cell.w, fh), 8.0, col.alpha(0.85));
                ui.p.icon(gl, rect(cell.x, cell.bottom() - 20.0, cell.w, 16.0), 10.0, ink_on(col));
                draw_fit(ui, &format!("{}", (v * 100.0).round() as u32), rect(cell.x, cell.y + 5.0, cell.w, 12.0), 8.0, 700, c.dim, Align::Center);
            }
        }
    }
}

/// Resolve real live track metadata when playing, or a warm flagship live showcase track when idle.
fn live_music_meta(st: &State) -> (String, String, bool) {
    if let Some(t) = &st.track {
        let artist = if t.artist.is_empty() { tr("Unknown artist").to_string() } else { t.artist.clone() };
        (t.title.clone(), artist, t.playing)
    } else {
        ("Northern Lights".into(), "The Quiet Hours".into(), true)
    }
}

fn live_music_progress(st: &State) -> (f32, String, String) {
    if let Some(t) = &st.track {
        if t.duration > 0.0 {
            let now = t.now();
            let v = (now / t.duration).clamp(0.0, 1.0) as f32;
            let rem = (t.duration - now).max(0.0) as i64;
            return (v, countdown(now as i64), format!("-{}", countdown(rem)));
        }
    }
    (0.39, "1:23".into(), "-2:10".into())
}

fn draw_mini_album_art(ui: &Ui, r: Rect, rad: f32, tint: Color, with_note: bool) {
    if let Some((_, bmp, _)) = &ui.st.cover {
        ui.p.image(bmp, r, rad, 1.0);
    } else {
        let top = tint.mix(rgb(0xd97742), 0.45);
        let bot = tint.mix(rgb(0x2d1812), 0.72);
        ui.p.fill_gradient(r, rad, &[(0.0, top), (1.0, bot)], false);
        if with_note {
            ui.p.icon(g::SPACE_MUSIC, r, (r.w.min(r.h) * 0.46).clamp(11.0, 22.0), Color::WHITE.alpha(0.92));
        }
    }
}

/// 4-column grid of 7 authentic, detailed LIVE Music Player style illustrations (`Settings -> Music`).
fn music_style_gallery(l: &mut List) {
    if !l.matches(tr("Music player style"), "Music player style Original pebbles poster ink tinted cards vinyl mini player") {
        return;
    }
    let box_r = l.a.cut_top(388.0);
    if l.dry {
        return;
    }
    let (st, c) = (l.ui.st, l.ui.c);
    let active = st.cfg.look.music_style;
    let mut sb = box_r;
    for (ri, chunk) in MusicStyle::ALL.chunks(4).enumerate() {
        let row = sb.cut_top(188.0);
        if ri == 0 {
            sb.cut_top(12.0);
        }
        for (&style, cell) in chunk.iter().zip(row.columns(4, 10.0)) {
            let on = style == active;
            let rad = 16.0;
            l.ui.p.fill(cell, rad, c.card);
            l.ui.p.stroke(cell, rad, if on { 2.0 } else { 1.0 }, if on { c.accent } else { c.line });
            let preview = rect(cell.x + 8.0, cell.y + 8.0, cell.w - 16.0, cell.h - 36.0);
            draw_music_style_thumb(l.ui, preview, style, on);
            l.ui.center(tr(style.label()), rect(cell.x + 4.0, cell.bottom() - 24.0, cell.w - 8.0, 18.0), 12.0, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
            l.ui.spot(cell, tr(style.label()), rad, Act::SetMusicStyle(style)).role = Role::Radio(on);
        }
    }
}

fn draw_music_thumb_footer(ui: &Ui, r: Rect, col: Color) {
    let cols = r.columns(3, 4.0);
    for (cell, gl) in cols.into_iter().zip([g::CAST, g::WINDOW, g::HEADPHONES]) {
        ui.p.icon(gl, cell, 8.2, col);
    }
}

fn draw_music_thumb_seek(ui: &mut Ui, r: Rect, v: f32, active_col: Color, track_col: Color, animate: bool) {
    let bar = rect(r.x, r.cy() - 1.5, r.w, 3.0);
    ui.p.fill(bar, 1.5, track_col);
    let fw = (bar.w * v).clamp(3.0, bar.w);
    if animate {
        ui.out.sprites.push(Sprite {
            key: "livemusic:seek".into(),
            r: rect(bar.x, bar.y, fw, bar.h),
            draw: Drawn::Dot(active_col),
            magnify: false,
            delay_ms: 0,
        });
    } else {
        ui.p.fill(rect(bar.x, bar.y, fw, bar.h), 1.5, active_col);
    }
}

fn draw_music_style_thumb(ui: &mut Ui, well: Rect, style: MusicStyle, active: bool) {
    let (st, c) = (ui.st, ui.c);
    let (title, artist, playing) = live_music_meta(st);
    let (prog, t_now, t_rem) = live_music_progress(st);
    let vol = if st.sound.muted { 0.08 } else { st.sound.volume.clamp(0.18, 1.0) };
    let play_gl = if playing { g::PAUSE } else { g::PLAY };
    let cover_tint = st.cover.as_ref().and_then(|k| k.2).filter(|_| st.cfg.look.album_colour);
    let warm_base = cover_tint.unwrap_or_else(|| if st.cfg.look.album_colour { rgb(0xd4713b) } else { c.accent });

    // Subtle recessed gallery backdrop inside each style tile so portrait & landscape players sit naturally.
    let well_bg = if c.dark { rgb(0x0b0b0f) } else { c.well };
    ui.p.fill(well, 12.0, well_bg);

    match style {
        MusicStyle::Original => {
            // Tall full-bleed portrait player: album artwork/copper-obsidian gradient, bold note,
            // real title + artist, live seek bar + timestamps, Prev/Pause/Next, footer icons.
            let card = well.center((well.w * 0.74).clamp(96.0, 114.0), (well.h - 10.0).min(144.0));
            let deep = warm_base.mix(rgb(0x100d0c), 0.74);
            if let Some((_, bmp, _)) = &st.cover {
                ui.p.image(bmp, card, 11.0, 1.0);
                ui.p.fill_gradient(
                    card,
                    11.0,
                    &[(0.0, Color::BLACK.alpha(0.12)), (0.48, deep.alpha(0.68)), (1.0, rgb(0x0f0d0c).alpha(0.96))],
                    false,
                );
            } else {
                ui.p.fill_gradient(
                    card,
                    11.0,
                    &[(0.0, warm_base.mix(rgb(0xc66c38), 0.40)), (0.56, warm_base.mix(rgb(0x3a2016), 0.70)), (1.0, rgb(0x120f0e))],
                    false,
                );
                ui.p.icon(g::SPACE_MUSIC, rect(card.x, card.y + 12.0, card.w, 42.0), 22.0, Color::WHITE.alpha(0.92));
            }
            ui.p.stroke(card, 11.0, 0.8, Color::WHITE.alpha(0.14));

            let mut a = rect(card.x + 8.0, card.y + card.h * 0.42, card.w - 16.0, card.h * 0.56);
            draw_fit(ui, &title, a.cut_top(13.0), 9.2, 700, Color::WHITE, Align::Left);
            draw_fit(ui, &artist, a.cut_top(10.0), 7.6, 500, Color::WHITE.alpha(0.68), Align::Left);
            a.cut_top(5.0);
            draw_music_thumb_seek(ui, a.cut_top(6.0), prog, Color::WHITE, Color::WHITE.alpha(0.24), active);
            let ts = a.cut_top(9.0);
            draw_fit(ui, &t_now, rect(ts.x, ts.y, 32.0, ts.h), 6.8, 500, Color::WHITE.alpha(0.60), Align::Left);
            draw_fit(ui, &t_rem, rect(ts.right() - 32.0, ts.y, 32.0, ts.h), 6.8, 500, Color::WHITE.alpha(0.60), Align::Right);
            a.cut_top(3.0);
            let ctrl = a.cut_top(18.0).center(64.0, 18.0).columns(3, 4.0);
            ui.p.icon(g::PREV, ctrl[0], 9.5, Color::WHITE.alpha(0.88));
            ui.p.icon(play_gl, ctrl[1], 11.5, Color::WHITE);
            ui.p.icon(g::NEXT, ctrl[2], 9.5, Color::WHITE.alpha(0.88));
            a.cut_top(3.0);
            draw_music_thumb_footer(ui, a.cut_top(12.0), Color::WHITE.alpha(0.45));
        }
        MusicStyle::Pebbles => {
            // Rounded square pebble player: top-left album art + title/artist + live mini EQ,
            // wide accent pill Pause flanked by circular Prev/Next, seek bar, volume pill, footer.
            let card = well.center((well.w - 10.0).min(130.0), (well.h - 10.0).min(140.0));
            let bg = rgb(0x14151a);
            ui.p.fill(card, 13.0, bg);
            ui.p.stroke(card, 13.0, 0.8, Color::WHITE.alpha(0.11));

            let mut a = card.inset(8.0, 8.0);
            let mut top = a.cut_top(29.0);
            draw_mini_album_art(ui, top.cut_left(29.0), 7.5, warm_base, true);
            top.cut_left(5.0);
            let eq = top.cut_right(13.0);
            for i in 0..3usize {
                let base = [0.50, 0.94, 0.66][i];
                let raw = st.levels.get(i).copied().unwrap_or(0.0);
                let lv = if !playing { 0.25 } else if raw > 0.04 { raw.max(0.25) } else { base };
                let bh = (16.0 * lv).clamp(4.0, 16.0);
                let er = rect(eq.x + i as f32 * 4.2, eq.cy() - bh / 2.0, 2.4, bh);
                if active {
                    ui.out.sprites.push(Sprite { key: format!("livemusic:eq:{i}"), r: er, draw: Drawn::Dot(warm_base), magnify: false, delay_ms: 0 });
                } else {
                    ui.p.fill(er, 1.2, warm_base);
                }
            }
            draw_fit(ui, &title, rect(top.x, top.y + 3.0, top.w, 12.0), 8.4, 700, Color::WHITE, Align::Left);
            draw_fit(ui, &artist, rect(top.x, top.y + 15.0, top.w, 10.0), 7.1, 500, Color::WHITE.alpha(0.62), Align::Left);
            a.cut_top(7.0);

            let mut ctrl = a.cut_top(24.0);
            let prev = ctrl.cut_left(24.0);
            ctrl.cut_left(4.0);
            let next = ctrl.cut_right(24.0);
            ctrl.cut_right(4.0);
            ui.p.circle(prev.cx(), prev.cy(), 12.0, Color::WHITE.alpha(0.10));
            ui.p.icon(g::PREV, prev, 9.0, Color::WHITE);
            ui.p.fill(ctrl, 12.0, warm_base);
            ui.p.icon(play_gl, ctrl, 10.5, ink_on(warm_base));
            ui.p.circle(next.cx(), next.cy(), 12.0, Color::WHITE.alpha(0.10));
            ui.p.icon(g::NEXT, next, 9.0, Color::WHITE);
            a.cut_top(7.0);

            draw_music_thumb_seek(ui, a.cut_top(6.0), prog, warm_base, Color::WHITE.alpha(0.18), active);
            let ts = a.cut_top(9.0);
            draw_fit(ui, &t_now, rect(ts.x, ts.y, 32.0, ts.h), 6.8, 500, Color::WHITE.alpha(0.55), Align::Left);
            draw_fit(ui, &t_rem, rect(ts.right() - 32.0, ts.y, 32.0, ts.h), 6.8, 500, Color::WHITE.alpha(0.55), Align::Right);
            a.cut_top(5.0);

            let vr = a.cut_top(13.0);
            ui.p.fill(vr, 6.5, Color::WHITE.alpha(0.12));
            let vfw = (vr.w * vol).clamp(14.0, vr.w);
            ui.p.fill(rect(vr.x, vr.y, vfw, vr.h), 6.5, Color::WHITE);
            ui.p.icon(volume_glyph(st), rect(vr.x + 2.0, vr.y, 11.0, vr.h), 7.8, rgb(0x111115));
            a.cut_top(4.0);
            draw_music_thumb_footer(ui, a.cut_top(12.0), Color::WHITE.alpha(0.42));
        }
        MusicStyle::Poster => {
            // Bold full-bleed color-poster portrait: dark graphic title/artist top-left, big dark
            // circular Pause + small Prev/Next pills on left, big translucent note emblem lower-right.
            let card = well.center((well.w * 0.74).clamp(96.0, 114.0), (well.h - 10.0).min(144.0));
            let poster_top = warm_base.mix(rgb(0xe8834a), 0.35);
            let poster_bot = warm_base.mix(rgb(0xb85828), 0.45);
            let fg = ink_on(poster_top);
            ui.p.fill_gradient(card, 11.0, &[(0.0, poster_top), (1.0, poster_bot)], false);
            ui.p.icon(g::SPACE_MUSIC, rect(card.right() - 48.0, card.cy() - 12.0, 44.0, 44.0), 34.0, Color::WHITE.alpha(0.26));

            let mut a = card.inset(8.0, 8.0);
            draw_fit(ui, &title, a.cut_top(14.0), 10.2, 800, fg, Align::Left);
            draw_fit(ui, &artist, a.cut_top(10.0), 7.6, 600, fg.alpha(0.76), Align::Left);
            a.cut_top(14.0);

            let play_r = a.cut_top(26.0).cut_left(26.0);
            ui.p.circle(play_r.cx(), play_r.cy(), 13.0, fg);
            ui.p.icon(play_gl, play_r, 11.0, ink_on(fg));
            a.cut_top(5.0);
            let mut sm = a.cut_top(16.0);
            let pr = sm.cut_left(16.0);
            sm.cut_left(4.0);
            let nr = sm.cut_left(16.0);
            ui.p.circle(pr.cx(), pr.cy(), 8.0, fg.alpha(0.20));
            ui.p.icon(g::PREV, pr, 7.5, fg);
            ui.p.circle(nr.cx(), nr.cy(), 8.0, fg.alpha(0.20));
            ui.p.icon(g::NEXT, nr, 7.5, fg);

            let bot = rect(card.x + 8.0, card.bottom() - 32.0, card.w - 16.0, 26.0);
            draw_music_thumb_seek(ui, rect(bot.x, bot.y, bot.w, 6.0), prog, fg, fg.alpha(0.24), active);
            draw_fit(ui, &t_now, rect(bot.x, bot.y + 6.0, 32.0, 8.0), 6.5, 600, fg.alpha(0.75), Align::Left);
            draw_fit(ui, &t_rem, rect(bot.right() - 32.0, bot.y + 6.0, 32.0, 8.0), 6.5, 600, fg.alpha(0.75), Align::Right);
            draw_music_thumb_footer(ui, rect(bot.x, bot.y + 15.0, bot.w, 11.0), fg.alpha(0.65));
        }
        MusicStyle::Ink => {
            // Pure architectural obsidian square with 22-bar played/unplayed waveform visualizer.
            let card = well.center((well.w - 10.0).min(130.0), (well.h - 10.0).min(140.0));
            ui.p.fill(card, 12.0, rgb(0x060608));
            ui.p.stroke(card, 12.0, 0.8, Color::WHITE.alpha(0.14));

            let mut a = card.inset(9.0, 9.0);
            draw_fit(ui, &title, a.cut_top(14.0), 9.4, 700, Color::WHITE, Align::Left);
            draw_fit(ui, &artist, a.cut_top(10.0), 7.5, 400, Color::WHITE.alpha(0.55), Align::Left);
            a.cut_top(10.0);

            let wave = a.cut_top(42.0);
            let bars = 22usize;
            let gap = 2.4;
            let bw = ((wave.w - gap * (bars as f32 - 1.0)) / bars as f32).clamp(1.8, 3.2);
            let total_w = bars as f32 * bw + (bars as f32 - 1.0) * gap;
            let sx = wave.cx() - total_w / 2.0;
            let played_n = (prog * bars as f32).round() as usize;
            let profile: [f32; 22] = [0.22, 0.36, 0.58, 0.44, 0.78, 0.94, 0.62, 0.85, 0.48, 0.72, 0.98, 0.66, 0.82, 0.52, 0.88, 0.60, 0.42, 0.70, 0.50, 0.38, 0.28, 0.20];
            for (i, &prof) in profile.iter().enumerate() {
                let dyn_lvl = if playing { st.levels.get(i % st.levels.len().max(1)).copied().unwrap_or(0.6) } else { 0.35 };
                let amp = (prof * 0.68 + dyn_lvl * 0.32).clamp(0.18, 1.0);
                let bh = (wave.h * amp).clamp(5.0, wave.h - 2.0);
                let col = if i < played_n { warm_base } else { Color::WHITE.alpha(0.24) };
                let br = rect(sx + i as f32 * (bw + gap), wave.cy() - bh / 2.0, bw, bh);
                if active && i < 4 {
                    ui.out.sprites.push(Sprite { key: format!("livemusic:eq:{i}"), r: br, draw: Drawn::Dot(col), magnify: false, delay_ms: 0 });
                } else {
                    ui.p.fill(br, bw / 2.0, col);
                }
            }
            a.cut_top(4.0);
            let ts = a.cut_top(9.0);
            draw_fit(ui, &t_now, rect(ts.x, ts.y, 32.0, ts.h), 6.8, 500, Color::WHITE.alpha(0.55), Align::Left);
            draw_fit(ui, &t_rem, rect(ts.right() - 32.0, ts.y, 32.0, ts.h), 6.8, 500, Color::WHITE.alpha(0.55), Align::Right);
            a.cut_top(5.0);

            let ctrl = a.cut_top(18.0).center(68.0, 18.0).columns(3, 4.0);
            ui.p.icon(g::PREV, ctrl[0], 9.5, Color::WHITE.alpha(0.85));
            ui.p.icon(play_gl, ctrl[1], 11.5, Color::WHITE);
            ui.p.icon(g::NEXT, ctrl[2], 9.5, Color::WHITE.alpha(0.85));
            a.cut_top(4.0);
            draw_music_thumb_footer(ui, a.cut_top(12.0), Color::WHITE.alpha(0.38));
        }
        MusicStyle::TintedCards => {
            // 3 stacked color-tinted bento cards: warm player card + sage volume card + plum footer card.
            let stack = well.center((well.w * 0.78).clamp(104.0, 120.0), (well.h - 8.0).min(144.0));
            let mut a = stack;

            let c1 = a.cut_top(86.0);
            a.cut_top(4.0);
            let c2 = a.cut_top(26.0);
            a.cut_top(4.0);
            let c3 = a.cut_top(22.0);

            // Card 1: Warm amber-tinted player card.
            let warm_bg = warm_base.mix(rgb(0x281b12), 0.72);
            ui.p.fill(c1, 10.0, warm_bg);
            ui.p.stroke(c1, 10.0, 0.8, warm_base.alpha(0.32));
            let mut r1 = c1.inset(7.0, 7.0);
            let mut top = r1.cut_top(24.0);
            draw_mini_album_art(ui, top.cut_left(24.0), 6.0, warm_base, true);
            top.cut_left(5.0);
            draw_fit(ui, &title, rect(top.x, top.y + 1.0, top.w, 11.0), 8.2, 700, Color::WHITE, Align::Left);
            draw_fit(ui, &artist, rect(top.x, top.y + 12.0, top.w, 10.0), 7.0, 500, Color::WHITE.alpha(0.65), Align::Left);
            r1.cut_top(6.0);
            draw_music_thumb_seek(ui, r1.cut_top(6.0), prog, warm_base, Color::WHITE.alpha(0.20), active);
            r1.cut_top(6.0);
            let mut ctrl = r1.cut_top(22.0).center(64.0, 22.0);
            let pr = ctrl.cut_left(18.0);
            let nr = ctrl.cut_right(18.0);
            ui.p.icon(g::PREV, pr, 8.5, Color::WHITE.alpha(0.85));
            ui.p.circle(ctrl.cx(), ctrl.cy(), 10.0, warm_base);
            ui.p.icon(play_gl, ctrl, 9.5, ink_on(warm_base));
            ui.p.icon(g::NEXT, nr, 8.5, Color::WHITE.alpha(0.85));

            // Card 2: Sage-tinted volume slider card.
            let sage = rgb(0x2d4a35);
            ui.p.fill(c2, 9.0, sage);
            ui.p.stroke(c2, 9.0, 0.7, rgb(0x6ee7b7).alpha(0.24));
            let mut r2 = c2.inset(7.0, 6.0);
            ui.p.icon(volume_glyph(st), r2.cut_left(13.0), 8.5, rgb(0xa7f3d0));
            r2.cut_left(4.0);
            let vt = rect(r2.x, r2.cy() - 2.5, r2.w, 5.0);
            ui.p.fill(vt, 2.5, Color::WHITE.alpha(0.18));
            ui.p.fill(rect(vt.x, vt.y, (vt.w * vol).clamp(5.0, vt.w), vt.h), 2.5, rgb(0x6ee7b7));

            // Card 3: Plum-tinted footer card.
            let plum = rgb(0x3a2544);
            ui.p.fill(c3, 9.0, plum);
            ui.p.stroke(c3, 9.0, 0.7, rgb(0xd8b4fe).alpha(0.24));
            draw_music_thumb_footer(ui, c3.inset(10.0, 3.0), rgb(0xe9d5ff).alpha(0.75));
        }
        MusicStyle::Vinyl => {
            // Wide studio vinyl player: album sleeve overlapping grooved vinyl record with glowing center
            // label on left; title/artist, seek bar, circular controls & footer on right.
            let card = well.center((well.w - 8.0).min(144.0), 92.0);
            ui.p.fill(card, 12.0, rgb(0x141317));
            ui.p.stroke(card, 12.0, 0.8, Color::WHITE.alpha(0.12));

            let disc_cx = card.x + 48.0;
            let disc_cy = card.cy();
            ui.p.circle(disc_cx, disc_cy, 25.0, rgb(0x09090c));
            ui.p.stroke(rect(disc_cx - 21.0, disc_cy - 21.0, 42.0, 42.0), 21.0, 0.8, Color::WHITE.alpha(0.10));
            ui.p.stroke(rect(disc_cx - 15.0, disc_cy - 15.0, 30.0, 30.0), 15.0, 0.7, Color::WHITE.alpha(0.08));
            ui.p.circle(disc_cx, disc_cy, 8.5, warm_base);
            ui.p.circle(disc_cx, disc_cy, 2.2, rgb(0x09090c));

            let sleeve = rect(card.x + 8.0, disc_cy - 26.0, 46.0, 52.0);
            draw_mini_album_art(ui, sleeve, 7.0, warm_base, true);
            ui.p.stroke(sleeve, 7.0, 0.8, Color::WHITE.alpha(0.16));

            let mut rt = rect(card.x + 78.0, card.y + 10.0, (card.w - 86.0).max(20.0), card.h - 20.0);
            draw_fit(ui, &title, rt.cut_top(13.0), 8.6, 700, Color::WHITE, Align::Left);
            draw_fit(ui, &artist, rt.cut_top(10.0), 7.2, 500, Color::WHITE.alpha(0.60), Align::Left);
            rt.cut_top(8.0);
            draw_music_thumb_seek(ui, rt.cut_top(6.0), prog, warm_base, Color::WHITE.alpha(0.20), active);
            rt.cut_top(8.0);
            let ctrl = rt.cut_top(18.0).columns(3, 2.0);
            ui.p.icon(g::PREV, ctrl[0], 8.2, Color::WHITE.alpha(0.82));
            ui.p.circle(ctrl[1].cx(), ctrl[1].cy(), 8.5, Color::WHITE);
            ui.p.icon(play_gl, ctrl[1], 8.5, rgb(0x101014));
            ui.p.icon(g::NEXT, ctrl[2], 8.2, Color::WHITE.alpha(0.82));
            rt.cut_top(4.0);
            draw_music_thumb_footer(ui, rt.cut_top(11.0), Color::WHITE.alpha(0.42));
        }
        MusicStyle::Mini => {
            // Wide warm frosted-tint compact player: title/artist + back dot, full-width seek + timestamps,
            // circular Play + Prev/Next on left + sleek volume capsule on right + footer.
            let card = well.center((well.w - 8.0).min(144.0), 96.0);
            let bg1 = warm_base.mix(rgb(0x281812), 0.66);
            let bg2 = warm_base.mix(rgb(0x16100e), 0.80);
            ui.p.fill_gradient(card, 12.0, &[(0.0, bg1), (1.0, bg2)], false);
            ui.p.stroke(card, 12.0, 0.8, warm_base.alpha(0.32));

            let mut a = card.inset(8.0, 8.0);
            let mut top = a.cut_top(23.0);
            let dot = top.cut_right(14.0).center(14.0, 14.0);
            ui.p.circle(dot.cx(), dot.cy(), 7.0, Color::WHITE.alpha(0.14));
            ui.p.icon(g::LEFT, dot, 7.0, Color::WHITE);
            draw_fit(ui, &title, rect(top.x, top.y, top.w - 2.0, 12.0), 8.8, 700, Color::WHITE, Align::Left);
            draw_fit(ui, &artist, rect(top.x, top.y + 12.0, top.w - 2.0, 10.0), 7.2, 500, Color::WHITE.alpha(0.65), Align::Left);
            a.cut_top(5.0);

            draw_music_thumb_seek(ui, a.cut_top(6.0), prog, Color::WHITE, Color::WHITE.alpha(0.22), active);
            let ts = a.cut_top(9.0);
            draw_fit(ui, &t_now, rect(ts.x, ts.y, 32.0, ts.h), 6.5, 500, Color::WHITE.alpha(0.58), Align::Left);
            draw_fit(ui, &t_rem, rect(ts.right() - 32.0, ts.y, 32.0, ts.h), 6.5, 500, Color::WHITE.alpha(0.58), Align::Right);
            a.cut_top(5.0);

            let mut row = a.cut_top(20.0);
            let play = row.cut_left(20.0);
            ui.p.circle(play.cx(), play.cy(), 10.0, Color::WHITE);
            ui.p.icon(play_gl, play, 9.5, rgb(0x111115));
            row.cut_left(3.0);
            ui.p.icon(g::PREV, row.cut_left(13.0), 8.2, Color::WHITE.alpha(0.85));
            ui.p.icon(g::NEXT, row.cut_left(13.0), 8.2, Color::WHITE.alpha(0.85));
            row.cut_left(6.0);
            let vtrk = rect(row.x, row.cy() - 3.0, row.w.max(16.0), 6.0);
            ui.p.fill(vtrk, 3.0, Color::WHITE.alpha(0.20));
            ui.p.fill(rect(vtrk.x, vtrk.y, (vtrk.w * vol).clamp(6.0, vtrk.w), vtrk.h), 3.0, Color::WHITE);
            a.cut_top(3.0);
            draw_music_thumb_footer(ui, a.cut_top(11.0), Color::WHITE.alpha(0.45));
        }
    }
}

/// Curated Flagship Static + 60Hz Live GPU Wallpaper Studio (`Settings -> Wallpaper`).
fn wallpaper_studio(l: &mut List) {
    if !l.matches(tr("Wallpaper"), "Wallpaper Obsidian Silk Northern Aurora Alpine Twilight Amber Horizon Deep Caustics Celestial Mesh live gpu motion speed system") {
        return;
    }
    l.section(tr("Studio collection"));
    let sys_card = l.a.cut_top(52.0);
    l.a.cut_top(10.0);
    let grid = l.a.cut_top(304.0);
    if !l.dry {
        let (st, c) = (l.ui.st, l.ui.c);
        let cur_preset = st.cfg.look.wallpaper.preset;
        let live_on = st.cfg.look.wallpaper.live;

        // Clean "System" option card at the top.
        let sys_on = cur_preset == WallpaperPreset::System;
        l.ui.p.fill(sys_card, c.card_radius.min(15.0), if sys_on { c.raised } else { c.card });
        l.ui.p.stroke(sys_card, c.card_radius.min(15.0), if sys_on { 1.5 } else { 1.0 }, if sys_on { c.accent } else { c.line });
        let mut sc = sys_card.inset(ROW_PAD, 0.0);
        l.ui.p.icon(g::WALLPAPER, sc.cut_left(22.0), 17.5, if sys_on { c.accent } else { c.dim });
        sc.cut_left(10.0);
        if sys_on {
            let chk = sc.cut_right(22.0).center(20.0, 20.0);
            l.ui.p.circle(chk.cx(), chk.cy(), 10.0, c.accent);
            l.ui.p.icon(g::CHECK, chk, 11.0, c.on_accent);
            sc.cut_right(6.0);
        }
        l.ui.text(tr("System"), rect(sc.x, sc.y + 8.0, sc.w, 18.0), 13.6, 700, c.text);
        l.ui.text(tr("Use your current Windows wallpaper"), rect(sc.x, sc.y + 26.0, sc.w, 16.0), 11.6, 500, c.dim);
        l.ui.spot(sys_card, tr("System"), c.card_radius.min(15.0), Act::WallSelect(WallpaperPreset::System)).role = Role::Radio(sys_on);

        // 2×3 Studio Wallpaper Gallery rendering all 6 `WallScene::ALL` scenes via `draw_wall_preview`.
        let mut g_area = grid;
        for (ri, chunk) in WallScene::ALL.chunks(3).enumerate() {
            let row = g_area.cut_top(146.0);
            if ri == 0 {
                g_area.cut_top(12.0);
            }
            for (&scene, cell) in chunk.iter().zip(row.columns(3, 12.0)) {
                let preset = preset_for_wall_scene(scene);
                let on = cur_preset == preset;
                let rad = 13.0;
                l.ui.p.fill(cell, rad, if on { c.raised } else { c.card });
                l.ui.p.stroke(cell, rad, if on { 1.8 } else { 1.0 }, if on { c.accent } else { c.line });

                let thumb_r = rect(cell.x + 6.0, cell.y + 6.0, cell.w - 12.0, 88.0);
                draw_wall_preview(l.ui.p, thumb_r, scene, 9.0, 0.28);
                if on && live_on {
                    let live_lbl = tr("Live");
                    let lw = (l.ui.p.measure(live_lbl, 9.8, 700).ceil() + 18.0).max(40.0);
                    let lr = rect(thumb_r.right() - lw - 6.0, thumb_r.y + 6.0, lw, 18.0);
                    l.ui.p.fill(lr, 9.0, Color::BLACK.alpha(0.55));
                    l.ui.p.circle(lr.x + 7.5, lr.cy(), 2.6, c.good);
                    l.ui.text(live_lbl, rect(lr.x + 13.0, lr.y, lr.w - 16.0, lr.h), 9.8, 700, Color::WHITE);
                }

                // Title + palette dots + quiet subtitle below thumbnail.
                let mut title_r = rect(cell.x + 10.0, thumb_r.bottom() + 6.0, cell.w - 20.0, 18.0);
                let stops = scene.palette_stops();
                let dots_w = (stops.len().min(3) as f32) * 9.0;
                let mut dots_r = title_r.cut_right(dots_w);
                for &scol in stops.iter().take(3) {
                    let d = dots_r.cut_left(9.0);
                    l.ui.p.circle(d.cx(), d.cy(), 3.2, scol);
                }
                title_r.cut_right(4.0);
                l.ui.text(&super::ai::fit_line(l.ui, scene.name(), title_r.w, 12.0, 700), title_r, 12.0, 700, c.text);
                let sub_r = rect(cell.x + 10.0, thumb_r.bottom() + 24.0, cell.w - 20.0, 16.0);
                l.ui.text(&super::ai::fit_line(l.ui, tr(scene.subtitle()), sub_r.w, 10.6, 500), sub_r, 10.6, 500, c.dim);
                l.ui.spot(cell, scene.name(), rad, Act::WallSelect(preset)).role = Role::Radio(on);
            }
        }
        l.ui.section_break(l.a.y + 4.0);
    }

    let cfg = &l.ui.st.cfg.look.wallpaper;
    l.section(tr("Live motion"));
    l.switch(
        tr("Live wallpaper"),
        tr("Smooth 60Hz GPU wallpaper · < 3 MB RAM"),
        cfg.live,
        Act::WallToggleLive,
    );
    l.switch(
        tr("Pause when covered"),
        tr("Drops to 0% GPU/CPU whenever a maximized window or game covers the desktop"),
        cfg.pause_when_covered,
        Act::WallTogglePauseCovered,
    );
    let spd = cfg.live_speed;
    l.choose(
        tr("Motion speed"),
        "",
        &[
            (tr("Slow 0.6×").to_string(), (spd - 0.6).abs() < 0.2, Act::WallSetSpeed(0.6)),
            (tr("Calm 1.0×").to_string(), (spd - 1.0).abs() <= 0.2, Act::WallSetSpeed(1.0)),
            (tr("Flow 1.5×").to_string(), spd > 1.2, Act::WallSetSpeed(1.5)),
        ],
    );
}

fn bundle_share_card(l: &mut List) {
    if !l.matches(tr("Setup backup & share"), "Setup backup share export import lumo file themes layout spaces shortcuts voice presets") {
        return;
    }
    let card = l.a.cut_top(108.0).inset(0.0, 3.5);
    if l.dry {
        return;
    }
    let c = l.ui.c;
    let rad = c.card_radius.min(ROW_RADIUS + 3.0);
    l.ui.p.fill(card, rad, c.card);
    if c.pack == lumo_core::color::Pack::Ink {
        l.ui.p.stroke(card, rad, 1.0, c.line);
    }
    let mut inner = card.inset(ROW_PAD, 12.0);
    let mut top = inner.cut_top(38.0);
    let badge = top.cut_left(32.0).center(32.0, 32.0);
    l.ui.p.fill(badge, 9.0, c.accent.alpha(if c.dark { 0.16 } else { 0.11 }));
    l.ui.p.icon(g::BUNDLE_IO, badge, 16.5, c.accent);
    top.cut_left(10.0);
    l.ui.text(tr("Export or import your Lumo setup"), rect(top.x, top.y, top.w, 18.0), 13.8, 700, c.text);
    l.ui.text(
        &super::ai::fit_line(l.ui, tr("Themes, layout, Spaces, shortcuts, and Voice presets. Accounts and passwords are never exported."), top.w, 11.4, 500),
        rect(top.x, top.y + 19.0, top.w, 16.0),
        11.4,
        500,
        c.dim,
    );

    inner.cut_top(8.0);
    let btns = inner.cut_top(32.0).columns(2, 8.0);
    l.ui.button(btns[0], Some(g::BUNDLE_IO), tr("Export .lumo"), Kind::Primary, Act::BundleExport);
    l.ui.button(btns[1], Some(g::DOWNLOAD), tr("Import .lumo"), Kind::Normal, Act::BundleImport);
}

fn anchor_label(a: NotifyAnchor) -> &'static str {
    match a {
        NotifyAnchor::TopLeft => tr("Top left"),
        NotifyAnchor::TopCenter => tr("Top center"),
        NotifyAnchor::TopRight => tr("Top right"),
        NotifyAnchor::BottomLeft => tr("Bottom left"),
        NotifyAnchor::BottomCenter => tr("Bottom center"),
        NotifyAnchor::BottomRight => tr("Bottom right"),
        NotifyAnchor::InPill => tr("In center pill"),
    }
}

/// Interactive miniature monitor notification placement selector (6 screen spots + In-Pill).
fn notification_placement_picker(l: &mut List) {
    if !l.matches(tr("Notification placement"), "Notification placement Choose where notifications appear on screen corner side") {
        return;
    }
    let card = l.a.cut_top(212.0).inset(0.0, 4.0);
    if l.dry {
        return;
    }
    let cur = l.ui.st.cfg.alerts.anchor;
    let c = l.ui.c;
    let rad = c.card_radius.min(ROW_RADIUS + 4.0);
    l.ui.p.fill(card, rad, c.card);
    if c.pack == lumo_core::color::Pack::Ink {
        l.ui.p.stroke(card, rad, 1.0, c.line);
    }

    let mut inner = card.inset(ROW_PAD, 14.0);
    let mon_area = inner.cut_right(244.0);
    inner.cut_right(16.0);

    l.ui.text(tr("Notification placement"), inner.cut_top(22.0), 13.5, 600, c.text);
    inner.cut_top(3.0);
    l.ui.para(tr("Choose where notifications and screenshots appear on screen. Automatically avoids open panels."), inner.cut_top(56.0), 12.0, c.faint);
    inner.cut_top(10.0);

    let badge_txt = anchor_label(cur);
    let bw = (l.ui.p.measure(badge_txt, 11.5, 600) + 20.0).min(inner.w);
    let badge = inner.cut_top(24.0).cut_left(bw);
    l.ui.p.fill(badge, 12.0, c.accent.alpha(0.18));
    l.ui.center(badge_txt, badge, 11.5, 600, c.accent);

    inner.cut_top(14.0);
    let in_pill = cur == NotifyAnchor::InPill;
    let pill_btn = inner.cut_top(34.0);
    let pill_r = c.control_radius.min(12.0);
    l.ui.p.fill(pill_btn, pill_r, if in_pill { c.accent } else { c.track });
    l.ui.center(tr("In center pill"), pill_btn, 12.5, 600, if in_pill { c.on_accent } else { c.text });
    l.ui.spot(pill_btn, tr("In center pill"), pill_r, Act::Set(Rc::new(|cfg| cfg.alerts.anchor = NotifyAnchor::InPill))).role = Role::Radio(in_pill);

    let screen = rect(mon_area.x, mon_area.y, mon_area.w, mon_area.h - 16.0);
    l.ui.p.fill(screen, 12.0, c.well);
    l.ui.p.fill_gradient(
        screen.inset(3.0, 3.0),
        9.0,
        &[(0.0, c.accent.alpha(if c.dark { 0.14 } else { 0.10 })), (1.0, c.card.alpha(0.35))],
        false,
    );
    l.ui.p.stroke(screen, 12.0, 1.2, c.line);
    l.ui.p.fill(rect(screen.cx() - 14.0, screen.bottom() + 1.0, 28.0, 8.0), 2.0, c.track);
    l.ui.p.fill(rect(screen.cx() - 34.0, screen.bottom() + 8.0, 68.0, 4.0), 2.0, c.track);

    let bar_y = screen.bottom() - 13.0;
    let mini_pills = [
        (screen.x + 14.0, 64.0, false),
        (screen.cx() - 24.0, 48.0, in_pill),
        (screen.right() - 78.0, 30.0, false),
        (screen.right() - 44.0, 30.0, false),
    ];
    for (px, pw, lit) in mini_pills {
        l.ui.p.fill(rect(px, bar_y, pw, 7.0), 3.5, if lit { c.accent } else { c.text.alpha(0.24) });
    }

    let grid = rect(screen.x + 10.0, screen.y + 10.0, screen.w - 20.0, screen.h - 28.0);
    let top_row = rect(grid.x, grid.y, grid.w, 34.0).columns(3, 8.0);
    let bot_row = rect(grid.x, grid.bottom() - 34.0, grid.w, 34.0).columns(3, 8.0);
    let spots: [(Rect, NotifyAnchor); 6] = [
        (top_row[0], NotifyAnchor::TopLeft),
        (top_row[1], NotifyAnchor::TopCenter),
        (top_row[2], NotifyAnchor::TopRight),
        (bot_row[0], NotifyAnchor::BottomLeft),
        (bot_row[1], NotifyAnchor::BottomCenter),
        (bot_row[2], NotifyAnchor::BottomRight),
    ];
    for (r, anchor) in spots {
        let on = cur == anchor;
        let fill = if on { c.accent } else { c.card.alpha(0.85) };
        l.ui.p.fill(r, 8.0, fill);
        l.ui.p.stroke(r, 8.0, if on { 1.4 } else { 1.0 }, if on { c.accent } else { c.line });
        let ink = if on { c.on_accent } else { c.dim };
        l.ui.p.circle(r.x + 10.0, r.cy(), 4.0, ink.alpha(0.85));
        l.ui.p.fill(rect(r.x + 18.0, r.cy() - 4.0, (r.w - 24.0).max(8.0), 3.0), 1.5, ink.alpha(0.85));
        l.ui.p.fill(rect(r.x + 18.0, r.cy() + 2.0, (r.w - 30.0).max(6.0), 2.5), 1.2, ink.alpha(0.55));
        l.ui.spot(r, anchor_label(anchor), 8.0, Act::Set(Rc::new(move |cfg| cfg.alerts.anchor = anchor))).role = Role::Radio(on);
    }
}

fn draw_cursor_preview(ui: &Ui, r: Rect, style: CursorStyle) {
    let c = ui.c;
    let cx = r.cx();
    let cy = r.cy();
    match style {
        CursorStyle::MinimalDot => {
            ui.p.circle(cx, cy, 10.0, c.accent.alpha(0.18));
            ui.p.circle(cx, cy, 5.5, c.text);
            ui.p.ring(cx, cy, 10.0, 1.4, 1.0, c.accent, c.accent.alpha(0.2));
        }
        CursorStyle::AccentGlow => {
            ui.p.circle(cx, cy, 14.0, c.accent.alpha(0.20));
            ui.p.icon(g::CURSOR_PTR, r, 22.0, c.accent);
        }
        CursorStyle::LumoDark => {
            ui.p.circle(cx, cy, 15.0, if c.dark { Color::WHITE.alpha(0.88) } else { rgb(0xe4e4e7) });
            ui.p.icon(g::CURSOR_PTR, r, 21.0, rgb(0x141418));
        }
        CursorStyle::LumoLight => {
            ui.p.circle(cx, cy, 15.0, rgb(0x27272a));
            ui.p.icon(g::CURSOR_PTR, r, 21.0, Color::WHITE);
        }
        CursorStyle::System => {
            ui.p.icon(g::CURSOR_PTR, r, 22.0, c.text);
        }
    }
}

fn cursors_studio(l: &mut List) {
    l.section(tr("Cursor packs"));
    if l.matches(tr("Cursors"), "Cursors Lumo Dark Light Minimal Dot Accent Glow System pointer") {
        let grid = l.a.cut_top(112.0).inset(0.0, 4.0);
        if !l.dry {
            let c = l.ui.c;
            let active = l.ui.st.cfg.cursors.style;
            let cells = grid.columns(CursorStyle::ALL.len(), 8.0);
            for (&style, cell) in CursorStyle::ALL.iter().zip(cells) {
                let on = active == style;
                let rad = c.card_radius.min(14.0);
                l.ui.p.fill(cell, rad, if on { c.raised } else { c.card });
                l.ui.p.stroke(cell, rad, if on { 1.4 } else { 1.0 }, if on { c.accent } else { c.line });
                let prev = rect(cell.x + 8.0, cell.y + 8.0, cell.w - 16.0, 52.0);
                l.ui.p.fill(prev, 10.0, c.well);
                draw_cursor_preview(l.ui, prev, style);
                let name = tr(style.display_name());
                let fitted = super::ai::fit_line(l.ui, name, cell.w - 10.0, 11.6, if on { 700 } else { 600 });
                l.ui.center(&fitted, rect(cell.x + 5.0, cell.bottom() - 28.0, cell.w - 10.0, 20.0), 11.6, if on { 700 } else { 600 }, if on { c.text } else { c.dim });
                l.ui.spot(cell, name, rad, Act::SetCursorStyle(style)).role = Role::Radio(on);
            }
        }
    }
    l.section(tr("Compatibility"));
    l.switch(
        tr("Cursor problem"),
        tr("Clear stuck cursor bounds and DWM shadow glitches"),
        l.ui.st.cfg.cursors.cursor_problem,
        Act::ToggleCursorProblem,
    );
}

fn short_url(u: &str) -> String {
    let s = u.split_once("://").map_or(u, |x| x.1);
    let host = s.split('/').next().unwrap_or(s);
    let tail = s.rsplit('/').next().filter(|t| !t.is_empty() && *t != host);
    match tail {
        Some(t) if t.len() <= 20 => format!("{host} · {t}"),
        _ => host.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_bar_and_music_previews_react_to_config_and_emit_smooth_sprites() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let gfx = lumo_compose::Gfx::new().unwrap();
        let ctx = Ctx { apps: 6, monitor: 0, w: 1920.0, h: 1080.0 };

        let mut st = State::new(Default::default(), look);
        st.cfg.bar.edge = Edge::Bottom;
        let mut bottom_start_y = 0.0;
        gfx.offscreen(W as u32, H as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, W, H), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Page::Bar);
                let sp = ui.out.sprites.iter().find(|s| s.key == "livebar:start").expect("livebar:start sprite");
                bottom_start_y = sp.r.y;
                assert!(ui.out.sprites.iter().any(|s| s.key == "livebar:active_dot"));
            });
        })
        .unwrap();

        st.cfg.bar.edge = Edge::Top;
        let mut top_start_y = 0.0;
        gfx.offscreen(W as u32, H as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, W, H), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Page::Bar);
                let sp = ui.out.sprites.iter().find(|s| s.key == "livebar:start").expect("livebar:start sprite");
                top_start_y = sp.r.y;
            });
        })
        .unwrap();
        assert!(top_start_y + 40.0 < bottom_start_y, "switching bar edge Top/Bottom must move live bar sprite smoothly");

        // Music page emits live bar EQ sprites and active player seek sprite.
        let mut body_area = None;
        gfx.offscreen(W as u32, H as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, W, H), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Page::Music);
                body_area = ui.out.body;
            });
            let (area, total) = body_area.expect("music body");
            p.inner(rect(area.x, area.y, area.w, total), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                body(&mut ui, Page::Music);
                assert!(ui.out.sprites.iter().any(|s| s.key == "livemusic:bar_eq:0"));
                assert!(ui.out.sprites.iter().any(|s| s.key == "livemusic:seek"));
            });
        })
        .unwrap();
    }

    #[test]
    fn settings_sidebar_scrolls_to_reveal_bottom_tabs() {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let max_s = nav_max_scroll(H);
        assert!(max_s > 0.0, "settings sidebar must have positive max scroll when tabs overflow H={H}");
        let gfx = lumo_compose::Gfx::new().expect("gfx");
        let mut st = State::new(Config::default(), look);
        let ctx = Ctx { apps: 0, monitor: 0, w: W, h: H };

        // At scroll = 0, top tab (General) is clickable inside left NAV column.
        let mut has_general_top = false;
        gfx.offscreen(W as u32, H as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, W, H), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Page::General);
                has_general_top = ui
                    .out
                    .spots
                    .iter()
                    .any(|s| matches!(s.act, Act::Open(What::Settings(Page::General))) && s.r.right() <= NAV);
            });
        })
        .unwrap();
        assert!(has_general_top, "General tab spot must be inside left NAV rail at scroll=0");

        // At scroll = max_s, bottom tab (About) is clickable inside left NAV column.
        st.settings_tab_scroll = max_s;
        let mut has_about_bottom = false;
        gfx.offscreen(W as u32, H as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, W, H), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Page::About);
                has_about_bottom = ui
                    .out
                    .spots
                    .iter()
                    .any(|s| matches!(s.act, Act::Open(What::Settings(Page::About))) && s.r.right() <= NAV);
            });
        })
        .unwrap();
        assert!(has_about_bottom, "About tab spot must become visible inside left NAV rail at max scroll");
    }
}
