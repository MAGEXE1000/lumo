//! What each piece of glass shows. Views only read the state; clicking returns an `Act`.
pub mod accounts;
pub mod ai;
pub mod background;
pub mod bar;
pub mod call;
pub mod clips;
pub mod editor;
pub mod home;
pub mod mail;
pub mod menu;
pub mod notifications;
pub mod quick;
pub mod settings;
pub mod shelf;
pub mod spaces;
pub mod start;
pub mod switcher;
pub mod tasks;
pub mod tools;
pub mod uninstall;
pub mod update;
pub mod vault;
pub mod voice;
pub mod weather_art;
pub mod welcome;
pub mod widgets;

use crate::state::*;
use crate::ui::{Ctx, Ui};
use lumo_compose::painter::Shared;

/// Parts of the state. A view is painted again only when one of its parts changed.
pub mod topic {
    pub const CLOCK: u32 = 1;
    pub const MEDIA: u32 = 1 << 1;
    pub const SOUND: u32 = 1 << 2;
    pub const NET: u32 = 1 << 3;
    pub const POWER: u32 = 1 << 4;
    pub const STATS: u32 = 1 << 5;
    pub const APPS: u32 = 1 << 6;
    pub const ICONS: u32 = 1 << 7;
    pub const NOTES: u32 = 1 << 8;
    pub const TRAY: u32 = 1 << 9;
    pub const WEATHER: u32 = 1 << 10;
    pub const AGENDA: u32 = 1 << 11;
    pub const LISTS: u32 = 1 << 12;
    pub const TIMER: u32 = 1 << 13;
    pub const SEARCH: u32 = 1 << 14;
    pub const LIMITS: u32 = 1 << 15;
    pub const GITHUB: u32 = 1 << 16;
    pub const SCREEN: u32 = 1 << 17;
    pub const WALL: u32 = 1 << 18;
    pub const EDIT: u32 = 1 << 19;
    pub const PRIVACY: u32 = 1 << 20;
    pub const PILL: u32 = 1 << 21;
    pub const VIEW: u32 = 1 << 22;
    pub const UPDATE: u32 = 1 << 23;
    pub const PLAYERS: u32 = 1 << 24;
    pub const MAIL: u32 = 1 << 25;
    pub const ALL: u32 = u32::MAX;
}

/// What a surface is called, for those who cannot see it.
pub fn title(st: &State, w: &What) -> String {
    use lumo_core::i18n::tr;
    match w {
        What::Home => tr("Home").into(),
        What::Music => tr("Music").into(),
        What::Tools => tr("Tools").into(),
        What::Calc => tr("Calculator").into(),
        What::Convert => tr("Convert").into(),
        What::Disk => tr("Disk cleanup").into(),
        What::Spaces => tr("Spaces").into(),
        What::EditSpace => tr("Edit space").into(),
        What::Habits => tr("Habits").into(),
        What::Notes => tr("Notes").into(),
        What::Call => st.active_live().map_or_else(|| tr("Call").into(), |c| c.info.app.clone()),
        What::Notifications => tr("Notifications").into(),
        What::Mail => tr("Mail").into(),
        What::Background => tr("In background").into(),
        What::Toast => st.active_toast().map_or_else(|| tr("Notifications").into(), |t| format!("{}: {}", t.note.app, t.note.title)),
        What::Start => tr("Start").into(),
        What::Code => tr("Login code").into(),
        What::Clips => tr("Clipboard").into(),
        What::Shelf => tr("File Shelf").into(),
        What::Ai => tr("AI Hub").into(),
        What::Vault => tr("Passwords").into(),
        What::Accounts => tr("Accounts").into(),
        What::Voice => tr("Voice Mixer").into(),
        What::Shot => tr("Screenshot").into(),
        What::DropPreview => "Drop".into(),
        What::ShotEditor => tr("Screenshot").into(),
        What::Uninstall => tr("Uninstall").into(),
        What::Tasks => tr("Task Manager").into(),
        What::Update => tr("New version").into(),
        What::Changelog => tr("What's New").into(),
        What::Quick(_) => tr("Quick settings").into(),
        What::Weather => tr("Weather").into(),
        What::Windows(id) => st.app_name(id),
        What::BarGroup(gid) => st
            .cfg
            .bar
            .bar_groups
            .iter()
            .find(|g| g.id == *gid)
            .map_or_else(|| tr("Group").into(), |g| g.name.clone()),
        What::Carried(w) => st.wins.iter().find(|x| x.hwnd == *w).map_or(String::new(), |x| x.title.clone()),
        What::Settings(_) => tr("Settings").into(),
        What::Welcome(_) => lumo_core::APP.into(),
        What::Switcher => tr("Switch windows").into(),
        What::Menu(Menu::Uninstall(id)) => menu::question(st, id),
        What::Menu(_) => tr("Menu").into(),
        What::Tip(t) => t.clone(),
        What::Island(i) | What::Widget(i) => settings::island_name(*i).into(),
    }
}

pub fn topics(w: &What) -> u32 {
    use lumo_core::config::Island as I;
    use topic::*;
    match w {
        What::Island(I::Pill) => PILL | TIMER | NOTES | ICONS | AGENDA | CLOCK | SOUND | LISTS | WEATHER | POWER,
        What::Island(I::Activity) => PILL | PRIVACY | SOUND | MEDIA | TIMER | ICONS | LISTS,
        What::Island(I::Clock) => CLOCK | NOTES | MAIL,
        What::Island(I::Status) => NET | SOUND | POWER | WEATHER | PRIVACY | TRAY,
        What::Island(I::Tray) => TRAY | ICONS,
        What::Island(I::ShowDesktop) => 0,
        What::Island(I::Apps) | What::Widget(I::Apps) => APPS | ICONS,
        What::Island(I::Memory | I::Cpu | I::Disk | I::Network) => STATS,
        What::Widget(I::Memory | I::Cpu | I::Disk | I::Network) => STATS | ICONS | VIEW,
        What::Island(I::Ai) | What::Widget(I::Ai) => LIMITS | CLOCK | VIEW | ICONS,
        What::Island(I::Github) | What::Widget(I::Github) => GITHUB,
        What::Island(I::ScreenTime) | What::Widget(I::ScreenTime) => SCREEN | ICONS | VIEW,
        What::Island(I::Wallpaper) | What::Widget(I::Wallpaper) => WALL | ICONS,
        What::Widget(_) => VIEW,
        What::Home => MEDIA | TIMER | NOTES | ICONS | AGENDA | CLOCK | LISTS | EDIT | VIEW | UPDATE | STATS | NET | PRIVACY | MAIL | WEATHER,
        What::Music => MEDIA | SOUND | ICONS | VIEW,
        What::Tools => TIMER | VIEW | EDIT | LISTS | NOTES | CLOCK | AGENDA,
        What::Calc | What::Convert => VIEW | EDIT,
        What::Disk => STATS | VIEW,
        What::Spaces | What::EditSpace => VIEW | EDIT | ICONS | APPS | LISTS,
        What::Habits => VIEW | EDIT | LISTS | CLOCK,
        What::Notes => VIEW | EDIT | LISTS,
        What::Call => PRIVACY | SOUND | TIMER | ICONS | PILL | VIEW,
        What::Notifications => NOTES | AGENDA | CLOCK | ICONS | VIEW | MAIL,
        What::Mail => MAIL | EDIT | VIEW | CLOCK,
        What::Background => TRAY | ICONS | STATS | VIEW,
        What::Toast => PILL | NOTES | ICONS | LISTS,
        What::Start => SEARCH | ICONS | APPS | EDIT | VIEW,
        What::Code => PILL | VIEW,
        What::Clips => LISTS | ICONS | EDIT | VIEW | CLOCK,
        What::Shelf => LISTS | ICONS | PILL | VIEW,
        What::Ai => LIMITS | ICONS | EDIT | VIEW | CLOCK,
        What::Vault => ICONS | EDIT | VIEW | CLOCK,
        What::Accounts => LIMITS | MAIL | ICONS | EDIT | VIEW,
        What::Voice => SOUND | EDIT | VIEW,
        What::Shot => PILL | LISTS | ICONS | VIEW,
        What::DropPreview => PILL | ICONS | VIEW,
        What::ShotEditor => VIEW | EDIT | ICONS,
        What::Uninstall => VIEW | APPS | ICONS,
        What::Tasks => VIEW | APPS | ICONS | STATS,
        What::Update | What::Changelog => UPDATE | VIEW,
        What::Switcher => VIEW | ICONS | EDIT,
        What::Quick(_) => SOUND | NET | POWER | TRAY | ICONS | VIEW | EDIT | TIMER,
        What::Weather => WEATHER | VIEW,
        What::Windows(_) => APPS | ICONS | PLAYERS | MEDIA,
        What::BarGroup(_) => APPS | ICONS | VIEW | EDIT,
        What::Carried(_) => APPS | ICONS,
        What::Menu(_) => VIEW,
        What::Tip(_) => 0,
        What::Settings(Page::Look | Page::Bar | Page::Panels | Page::Music) => {
            VIEW | EDIT | ICONS | UPDATE | WALL | CLOCK | MEDIA | SOUND | NET | POWER | APPS | WEATHER | NOTES | PILL
        }
        What::Settings(_) | What::Welcome(_) => VIEW | EDIT | ICONS | UPDATE | WALL,
    }
}

/// True only for views that emit `Ui::section_break(...)` card-gap cuts.
/// All other panels skip the scrap probe pass completely for instant opening!
pub fn has_chrome_breaks(w: &What) -> bool {
    matches!(w, What::Home | What::Start | What::Quick(_) | What::Tools | What::Call | What::Notifications)
}

/// What a surface is, in two parts: the panel around the list, and the list in it. The month
/// in Home is in neither: opening it only makes the panel taller, painted in place.
#[derive(Debug, PartialEq, Eq)]
pub struct Key {
    shell: String,
    content: String,
}

/// How much of a surface a change replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// The same list: paint in place.
    InPlace,
    /// The same panel, another list in it: the chrome stays, only the list cross-fades.
    Content,
    /// Another panel: the whole page cross-fades.
    Page,
}

pub fn change(old: &Key, new: &Key) -> Change {
    if old.shell != new.shell {
        Change::Page
    } else if old.content != new.content {
        Change::Content
    } else {
        Change::InPlace
    }
}

pub fn key(st: &State, w: &What) -> Key {
    use lumo_core::config::Island as I;
    let (shell, content) = match w {
        What::Island(I::Pill) => (
            match st.pill() {
                Pill::AppVolume => st.active_app_vol_osd().map_or_else(|| "appvol".into(), |o| format!("appvol:{}", o.app)),
                Pill::Media => format!("m{}", st.track.as_ref().map_or("", |t| t.title.as_str())),
                Pill::Shot => format!("s{}", st.shot.map_or(0, |s| s.id)),
                Pill::Toast => st.toast.as_ref().map_or(String::new(), |t| format!("t{}", t.seq)),
                Pill::Code => st.code.as_ref().map_or(String::new(), |c| format!("c{}{}", c.digits, c.compact as u8)),
                Pill::Call => st.active_call().map_or(String::new(), |c| format!("call:{}", c.info.key)),
                p => format!("{p:?}"),
            },
            String::new(),
        ),
        What::Island(I::Activity) => (
            match st.activity_pill() {
                Some(ActivityPill::Call) => format!("act:call:{}", st.active_call().map_or("", |c| c.info.key.as_str())),
                Some(ActivityPill::Recording) => format!("act:rec:{}", st.active_recording().map_or("", |c| c.info.key.as_str())),
                Some(ActivityPill::Media) => format!("act:media:{}", st.track.as_ref().map_or("", |t| t.title.as_str())),
                None => "act:none".into(),
            },
            String::new(),
        ),
        What::Island(i) => (format!("{i:?}"), String::new()),
        What::Toast => (
            st.active_toast().map_or_else(|| "toast:none".into(), |t| format!("toast:{}", t.seq)),
            String::new(),
        ),
        What::Home => ("home".into(), format!("{:?}:{:?}", st.tab, st.home_drawer)),
        What::Music => (
            format!("music:{}:{}", st.lyrics_open as u8, st.live_activities().len()),
            if st.lyrics_open { st.lyrics_key.clone() } else { String::new() },
        ),
        What::Tools => ("tools".into(), String::new()),
        What::Calc => ("calc".into(), format!("{:?}", st.calc_mode)),
        What::Convert => ("convert".into(), String::new()),
        What::Disk => ("disk".into(), format!("{:?}", st.disk_mode)),
        What::Spaces => ("spaces".into(), String::new()),
        What::EditSpace => ("edit-space".into(), String::new()),
        What::Habits => ("habits".into(), String::new()),
        What::Notes => ("notes".into(), String::new()),
        What::Call => (
            format!(
                "call:{}:{}:{}",
                st.active_live().is_some_and(|l| l.is_recording()) as u8,
                st.active_call().map_or("", |c| c.activity.key.as_str()),
                st.live_activities().len()
            ),
            String::new(),
        ),
        What::Notifications => ("notifications".into(), String::new()),
        What::Mail => (
            format!("mail:{}:{:?}", st.mail.setup as u8, st.mail.open_uid),
            format!(
                "{:?}:{}",
                st.mail.folder,
                (st.mail.folder == lumo_platform::mail::MailFolder::Inbox && st.mail.unread_only) as u8
            ),
        ),
        What::Background => ("background".into(), String::new()),
        What::Clips => ("clips".into(), format!("{:?}", st.sort)),
        What::Shelf => ("shelf".into(), format!("{}:{}:{}", st.shelf.len(), st.drag_over_shelf as u8, st.drop.active as u8)),
        What::DropPreview => ("drop-preview".into(), st.drop_preview.as_ref().map_or_else(String::new, |d| format!("{}:{}", d.name, d.size))),
        What::ShotEditor => ("shot-editor".into(), String::new()),
        What::Ai => ("ai".into(), format!("{}:{}", st.ai_connect.is_some() as u8, st.ai_device_flow.is_some() as u8)),
        What::Vault => (
            format!("vault:{}", st.vault.unlocked as u8),
            format!("{}:{:?}", st.vault.active_account.as_deref().unwrap_or(""), st.vault.adding),
        ),
        What::Accounts => ("accounts".into(), format!("{:?}", st.accounts_tab)),
        What::Voice => (
            "voice".into(),
            format!("{:?}:{:?}:{:?}:{}", st.voice.page, st.voice.mixer_slide, st.voice.section, st.voice.creating_preset as u8),
        ),
        What::Quick(Quick::Main) => (
            "quick-main".into(),
            if st.mixer { "mixer".into() } else { format!("tiles:{}", st.quick_page) },
        ),
        What::Quick(Quick::Look) => (
            format!("quick-look:{:?}:{:?}:{:?}", st.cfg.look.panel_look, st.theme_target, st.cfg.look.theme_for(st.theme_target)),
            String::new(),
        ),
        // Keep `shell` constant while searching so the Start glass springs smoothly in place via `Motion::resize()`.
        What::Start => (
            "start".into(),
            if !st.draft(Field::Search).trim().is_empty() {
                "search".into()
            } else {
                format!(
                    "browse:{}:{}:{}:{}",
                    st.start_all_apps as u8,
                    st.start_editing as u8,
                    st.open_group.as_deref().unwrap_or(""),
                    st.start_page
                )
            },
        ),
        // Keep `shell` constant so Inspecting -> Plan -> Running -> Done morphs smoothly in place!
        What::Uninstall => ("uninstall".into(), String::new()),
        What::Tasks => ("tasks".into(), format!("{:?}", st.tasks_mgr.tab)),
        // Keep `shell` constant so Available -> Fetching -> Ready -> Failed morphs smoothly in place!
        What::Update => ("update".into(), String::new()),
        What::Changelog => ("changelog".into(), String::new()),
        What::Settings(p) => ("settings".into(), format!("{p:?}:{}", st.draft(Field::SettingsSearch).trim().to_lowercase())),
        w => (format!("{w:?}"), String::new()),
    };
    Key { shell, content }
}

/// Size in units of the interface, before scaling.
pub fn size(st: &State, sh: &Shared, ctx: Ctx, w: &What) -> (f32, f32) {
    match w {
        What::Island(i) => bar::size(st, sh, ctx, *i),
        What::Home => home::size(st, ctx),
        What::Music => home::music_size(st, ctx),
        What::Tools => home::tools_size(st, ctx),
        What::Calc => tools::calc_size(st, ctx),
        What::Convert => tools::convert_size(ctx),
        What::Disk => tools::disk_size(st, ctx),
        What::Spaces => spaces::spaces_size(st, ctx),
        What::EditSpace => spaces::edit_space_size(st, ctx),
        What::Habits => spaces::habits_size(st, ctx),
        What::Notes => home::notes_size(ctx),
        What::Call => call::size(st, ctx),
        What::Notifications => notifications::size(st, ctx),
        What::Mail => mail::size(st, ctx),
        What::Background => background::size(st, ctx),
        What::Toast => bar::toast_size(st),
        What::Start => start::size(st, ctx),
        What::Code => bar::CODE_SIZE,
        What::Clips => clips::size(ctx),
        What::Shelf => shelf::size(st, ctx),
        What::Ai => ai::size(st, ctx),
        What::Vault => vault::size(st, ctx),
        What::Accounts => accounts::size(st, ctx),
        What::Voice => voice::size(st, ctx),
        What::Shot => clips::shot_size(st),
        What::DropPreview => shelf::drop_preview_size(st),
        What::ShotEditor => editor::size(st, ctx),
        What::Uninstall => uninstall::size(st, ctx),
        What::Tasks => tasks::size(st, ctx),
        What::Update => update::size(st, sh, ctx),
        What::Changelog => update::changelog_size(st, sh, ctx),
        What::Switcher => switcher::size(st, ctx),
        What::Quick(q) => quick::size(st, ctx, *q),
        What::Widget(_) | What::Weather | What::Windows(_) => widgets::size(st, ctx, w),
        What::BarGroup(gid) => {
            let n = st.cfg.bar.bar_groups.iter().find(|g| g.id == *gid).map_or(0, |g| g.apps.len());
            let editing = st.editing_bar_group.as_deref() == Some(gid.as_str());
            if editing {
                (356.0_f32.min(ctx.w - 24.0), 348.0_f32.min(ctx.h - 28.0))
            } else {
                let cols = n.clamp(2, 4);
                let rows = n.div_ceil(4).clamp(1, 2);
                let w = (cols as f32 * 78.0 + 32.0).clamp(248.0, 356.0);
                let h = 16.0 + 34.0 + 10.0 + rows as f32 * 82.0 + 16.0;
                (w.min(ctx.w - 24.0), h.min(ctx.h - 28.0))
            }
        }
        What::Carried(_) => widgets::PREVIEW,
        What::Menu(m) => menu::size(st, sh, ctx, m),
        What::Tip(t) => (sh.measure(t, 12.5, 600, None).0.min(420.0).ceil() + 24.0 + if swatch(t).is_some() { 22.0 } else { 0.0 }, 30.0),
        What::Settings(_) => (settings::W.min(ctx.w - 24.0), settings::H.min(ctx.h - 90.0)),
        What::Welcome(_) => welcome::SIZE,
    }
}

/// Whether one simply takes the place of the other, as colours under a moving pointer do.
pub fn flows(a: &What, b: &What) -> bool {
    matches!((a, b), (What::Tip(a), What::Tip(b)) if swatch(a).is_some() && swatch(b).is_some())
}
/// A tip that names a colour shows it too.
fn swatch(t: &str) -> Option<lumo_core::color::Color> {
    t.starts_with('#').then(|| lumo_core::color::Color::parse(t)).flatten()
}

/// Corner radius of the glass, driven by the active app-wide Design Pack.
pub fn radius(st: &State, w: &What, h: f32) -> f32 {
    let p = st.pal.panel_radius;
    let c = st.pal.card_radius;
    match w {
        What::Island(_) => (h / 2.0).min(p.min(26.0)),
        What::Toast => {
            if h <= 90.0 {
                (h / 2.0).min(30.0)
            } else {
                p.min(26.0)
            }
        }
        What::Menu(_) => (c + 2.0).clamp(14.0, 20.0),
        What::Carried(_) => c,
        What::Tip(_) => (st.pal.control_radius - 1.0).clamp(8.0, 14.0),
        What::Windows(_) | What::BarGroup(_) => 16.0,
        What::Widget(_) | What::Weather => (p - 2.0).max(16.0),
        _ => p,
    }
}

pub fn draw(ui: &mut Ui, w: &What) {
    match w {
        What::Island(i) => bar::draw(ui, *i),
        What::Home => home::draw(ui),
        What::Music => home::draw_music(ui),
        What::Tools => home::draw_tools(ui),
        What::Calc => tools::draw_calc(ui),
        What::Convert => tools::draw_convert(ui),
        What::Disk => tools::draw_disk(ui),
        What::Spaces => spaces::draw_spaces(ui),
        What::EditSpace => spaces::draw_edit_space(ui),
        What::Habits => spaces::draw_habits(ui),
        What::Notes => home::draw_notes(ui),
        What::Call => call::draw(ui),
        What::Notifications => notifications::draw(ui),
        What::Mail => mail::draw(ui),
        What::Background => background::draw(ui),
        What::Toast => bar::draw_toast(ui),
        What::Start => start::draw(ui),
        What::Code => bar::code(ui),
        What::Clips => clips::draw(ui),
        What::Shelf => shelf::draw(ui),
        What::Ai => ai::draw(ui),
        What::Vault => vault::draw(ui),
        What::Accounts => accounts::draw(ui),
        What::Voice => voice::draw(ui),
        What::Shot => clips::shot(ui),
        What::DropPreview => shelf::draw_drop_preview(ui),
        What::ShotEditor => editor::draw(ui),
        What::Uninstall => uninstall::draw(ui),
        What::Tasks => tasks::draw(ui),
        What::Update => update::draw(ui),
        What::Changelog => update::draw_changelog(ui),
        What::Switcher => switcher::draw(ui),
        What::Quick(q) => quick::draw(ui, *q),
        What::Widget(_) | What::Weather | What::Windows(_) | What::Carried(_) => widgets::draw(ui, w),
        What::BarGroup(gid) => {
            use lumo_core::i18n::tr;
            let (st, c) = (ui.st, ui.c);
            let mut a = ui.p.area().inset(16.0, 14.0);
            ui.out.entrance = Some(crate::ui::Entrance::card(0));
            let Some(group) = st.cfg.bar.bar_groups.iter().find(|g| g.id == *gid).cloned() else {
                ui.empty(a, crate::ui::g::APPS_GROUP, tr("Group"), "");
                return;
            };
            let editing = st.editing_bar_group.as_deref() == Some(gid.as_str());
            let title = if group.name.trim().is_empty() { tr("Group") } else { group.name.as_str() };

            // Clean floating group header: title + edit pencil + ungroup button.
            let mut head = a.cut_top(32.0);
            ui.section_break(a.y + 5.0);
            a.cut_top(10.0);

            let ungrp = head.cut_right(30.0).center(28.0, 28.0);
            ui.p.circle(ungrp.cx(), ungrp.cy(), 14.0, c.card);
            ui.p.icon(crate::ui::g::UNGROUP, ungrp, 14.0, c.dim);
            ui.spot(ungrp, tr("Ungroup"), 14.0, Act::BarGroupUngroup(gid.clone()))
                .tip = Some(tr("Ungroup").into());
            head.cut_right(6.0);

            let edit_r = head.cut_right(30.0).center(28.0, 28.0);
            ui.p.circle(edit_r.cx(), edit_r.cy(), 14.0, if editing { c.accent } else { c.card });
            ui.p.icon(
                if editing { crate::ui::g::CHECK } else { crate::ui::g::PENCIL },
                edit_r,
                14.0,
                if editing { c.on_accent } else { c.text },
            );
            ui.spot(
                edit_r,
                tr("Pick what goes in"),
                14.0,
                Act::BarGroupEdit(if editing { None } else { Some(gid.clone()) }),
            )
            .tip = Some(tr("Pick what goes in").into());
            head.cut_right(8.0);

            if editing {
                ui.text(tr("Pick what goes in"), head, 15.5, 700, c.text);
                // Group name edit field + checkable app grid below.
                ui.field(a.cut_top(34.0), Field::BarGroupName, tr("Group name"), Some(crate::ui::g::PENCIL), 12.5);
                a.cut_top(10.0);

                // Collect candidate apps (group members first + pinned/running taskbar apps).
                let mut candidates: Vec<String> = group.apps.clone();
                for t in st.tasks_on(ui.ctx.monitor) {
                    if !candidates.contains(&t.id) {
                        candidates.push(t.id);
                    }
                }
                for app in st.visible_apps().into_iter().take(16) {
                    if candidates.len() >= 12 {
                        break;
                    }
                    if !candidates.contains(&app.id) {
                        candidates.push(app.id.clone());
                    }
                }
                let cols = 4usize;
                for chunk in candidates.chunks(cols).take(3) {
                    let row = a.cut_top(74.0);
                    a.cut_top(6.0);
                    for (app_id, cell) in chunk.iter().zip(row.columns(cols, 6.0)) {
                        let in_grp = group.apps.contains(app_id);
                        let name = st.app_name(app_id);
                        ui.p.fill(cell, 12.0, if in_grp { c.raised } else { c.card });
                        ui.p.stroke(cell, 12.0, 1.0, if in_grp { c.accent.alpha(0.60) } else { c.line });
                        let key = st.cfg.bar.icons.get(app_id).unwrap_or(app_id);
                        ui.picture(&IconRef::App(key.clone()), lumo_core::rect(cell.cx() - 16.0, cell.y + 8.0, 32.0, 32.0));
                        if in_grp {
                            let chk = lumo_core::rect(cell.right() - 18.0, cell.y + 4.0, 14.0, 14.0);
                            ui.p.circle(chk.cx(), chk.cy(), 7.0, c.accent);
                            ui.p.icon(crate::ui::g::CHECK, chk, 8.5, c.on_accent);
                        }
                        let fitted = ai::fit_line(ui, &name, cell.w - 8.0, 10.6, if in_grp { 700 } else { 500 });
                        ui.center(&fitted, lumo_core::rect(cell.x + 4.0, cell.bottom() - 22.0, cell.w - 8.0, 16.0), 10.6, if in_grp { 700 } else { 500 }, c.text);
                        ui.spot(cell, &name, 12.0, Act::BarGroupToggleApp(gid.clone(), app_id.clone())).role = crate::ui::Role::Toggle(in_grp);
                    }
                }
            } else {
                ui.text(title, head, 15.5, 700, c.text);
                let cols = group.apps.len().clamp(2, 4);
                for chunk in group.apps.chunks(4).take(2) {
                    let row = a.cut_top(76.0);
                    a.cut_top(6.0);
                    for (app_id, cell) in chunk.iter().zip(row.columns(cols, 8.0)) {
                        let name = st.app_name(app_id);
                        ui.card(cell);
                        ui.p.stroke(cell, c.card_radius.min(12.0), 1.0, c.line);
                        let key = st.cfg.bar.icons.get(app_id).unwrap_or(app_id);
                        ui.picture(&IconRef::App(key.clone()), lumo_core::rect(cell.cx() - 18.0, cell.y + 10.0, 36.0, 36.0));
                        let fitted = ai::fit_line(ui, &name, cell.w - 8.0, 11.2, 600);
                        ui.center(&fitted, lumo_core::rect(cell.x + 4.0, cell.bottom() - 22.0, cell.w - 8.0, 16.0), 11.2, 600, c.text);
                        let s = ui.spot(cell, &name, c.card_radius.min(12.0), Act::App(app_id.clone()));
                        s.alt = Act::Open(What::Menu(Menu::App(app_id.clone())));
                    }
                }
            }
        }
        What::Menu(m) => menu::draw(ui, m),
        What::Tip(t) => {
            let mut a = ui.p.area();
            if let Some(c) = swatch(t) {
                a.cut_left(9.0);
                ui.p.fill(a.cut_left(16.0).center(16.0, 16.0), 5.0, c);
            }
            ui.center(t, a.inset(6.0, 0.0), 12.5, 600, ui.c.text)
        }
        What::Settings(p) => settings::draw(ui, *p),
        What::Welcome(n) => welcome::draw(ui, *n),
    }
}

/// The scrolled part, if `draw` declared one. The area is as wide as the window onto it.
pub fn body(ui: &mut Ui, w: &What) {
    match w {
        What::Home => home::body(ui),
        What::Music => home::music_body(ui),
        What::Disk => tools::disk_body(ui),
        What::Spaces => spaces::spaces_body(ui),
        What::EditSpace => spaces::edit_space_body(ui),
        What::Habits => spaces::habits_body(ui),
        What::Notes => home::notes_body(ui),
        What::Call => call::body(ui),
        What::Notifications => notifications::body(ui),
        What::Mail => mail::body(ui),
        What::Background => background::body(ui),
        What::Start => start::body(ui),
        What::Clips => clips::body(ui),
        What::Shelf => shelf::body(ui),
        What::Ai => ai::body(ui),
        What::Vault => vault::body(ui),
        What::Accounts => accounts::body(ui),
        What::Voice => voice::body(ui),
        What::Quick(q) => quick::body(ui, *q),
        What::Settings(p) => settings::body(ui, *p),
        What::Uninstall => uninstall::body(ui),
        What::Tasks => tasks::body(ui),
        What::Update => update::body(ui),
        What::Changelog => update::changelog_body(ui),
        What::Widget(_) | What::Weather | What::Windows(_) => widgets::body(ui, w),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_list_changes_under_the_same_chrome() {
        let look = lumo_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let home = key(&st, &What::Home);
        st.tab = Tab::Todo;
        let todo = key(&st, &What::Home);
        assert_eq!(change(&home, &todo), Change::Content);
        st.month = true;
        assert_eq!(change(&todo, &key(&st, &What::Home)), Change::InPlace);
        assert_eq!(change(&key(&st, &What::Settings(Page::General)), &key(&st, &What::Settings(Page::Look))), Change::Content);
        let clips = key(&st, &What::Clips);
        st.sort = lumo_core::stash::Sort::Pictures;
        assert_eq!(change(&clips, &key(&st, &What::Clips)), Change::Content);
        assert_eq!(change(&key(&st, &What::Quick(Quick::Main)), &key(&st, &What::Quick(Quick::Wifi))), Change::Page);
        let q0 = key(&st, &What::Quick(Quick::Main));
        st.quick_page = 1;
        assert_eq!(change(&q0, &key(&st, &What::Quick(Quick::Main))), Change::Content);
        let m0 = key(&st, &What::Mail);
        st.mail.folder = lumo_platform::mail::MailFolder::Starred;
        assert_eq!(change(&m0, &key(&st, &What::Mail)), Change::Content);
        let s0 = key(&st, &What::Start);
        st.start_page = 1;
        assert_eq!(change(&s0, &key(&st, &What::Start)), Change::Content);
        assert_eq!(change(&key(&st, &What::Welcome(0)), &key(&st, &What::Welcome(1))), Change::Page);
        assert_eq!(change(&home, &key(&st, &What::Settings(Page::General))), Change::Page);
    }
}
