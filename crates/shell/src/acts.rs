//! Doing what was asked for.
use crate::app::{App, Tick};
use crate::jobs;
use crate::overlay::{grows_from, panel_owner, Slot};
use crate::state::*;
use crate::surface::{Poke, STEP};
use crate::views::topic;
use lumo_core::config::{Edge, Hide, Space, SpaceApp, SpaceIcon, SpaceLayout};
use lumo_core::edit::TextBox;
use lumo_core::i18n::tr;
use lumo_core::removal::Remove;
use lumo_core::stash::StashKind;
use lumo_core::store::{Habit, OwnEvent, QuickNote, Todo};
use lumo_core::{quickadd, rect, Rect};
use lumo_platform as os;
use lumo_platform::{apps, audio, clipboard, desktop, media, net, notify, power, startup, taskbar, taskmgr, tray, util, wallpaper, wins};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::RECT;

/// Where an action was started.
#[derive(Clone, Copy)]
pub struct At {
    pub monitor: isize,
    pub slot: Slot,
    pub from: Rect,
    pub x: f32,
    pub y: f32,
}

impl App {
    pub fn show_desktop(&mut self) {
        self.close(false);
        if !taskbar::toggle_desktop() {
            self.say(tr("Show desktop"), tr("That did not work"));
        }
    }
    pub fn act(&mut self, a: Act, at: At) {
        // A menu is gone once something was chosen from it.
        if at.slot == Slot::Menu {
            self.close_menu();
        }
        match a {
            Act::None | Act::Slide(_) => {}
            Act::Open(What::Menu(m)) => {
                // A menu of the bar has nothing to do with the panel that is open next to it.
                if matches!(at.slot, Slot::Bar(i) if self.panel().is_some_and(|p| grows_from(&self.st, p) != Some(i))) {
                    self.close(false);
                }
                self.open_menu(What::Menu(m), at.monitor, at.x, at.y)
            }
            // It must not take the keyboard from whatever the screenshot is for.
            Act::Open(What::Shot) => self.open_soft(What::Shot, at.monitor, at.from),
            Act::Open(w) => {
                if w == What::Mail {
                    self.st.mail_owner = if matches!(at.slot, Slot::Bar(lumo_core::config::Island::Pill)) || matches!(self.panel(), Some(What::Home | What::Tools)) {
                        lumo_core::config::Island::Pill
                    } else {
                        lumo_core::config::Island::Clock
                    };
                }
                let from = matches!(w, What::Windows(_)).then_some(at.from);
                self.open(w, Some(at.monitor), from)
            }
            Act::Toggle(w) => {
                if w == What::Mail {
                    self.st.mail_owner = if matches!(at.slot, Slot::Bar(lumo_core::config::Island::Pill)) || matches!(self.panel(), Some(What::Home | What::Tools)) {
                        lumo_core::config::Island::Pill
                    } else {
                        lumo_core::config::Island::Clock
                    };
                }
                if self.is_open(&w, at.monitor) && !self.soft {
                    self.close(true)
                } else {
                    let from = (self.st.cfg.bar.floating_panels && panel_owner(&self.st, &w).is_some() || matches!(w, What::Widget(lumo_core::config::Island::Apps))).then_some(at.from);
                    self.open(w, Some(at.monitor), from)
                }
            }
            Act::Close => self.close(true),

            Act::App(id) => {
                if self.panel() == Some(&What::Widget(lumo_core::config::Island::Apps)) {
                    self.close(false);
                }
                self.app(&id, at.monitor);
            }
            Act::Windows(id) => self.open(What::Windows(id), Some(at.monitor), Some(at.from)),
            Act::Launch(id) => self.launch(id, false),
            Act::Admin(id) => {
                self.expect();
                self.close(false);
                self.starts(&id);
                let target = self
                    .st
                    .app(&id)
                    .map(|a| if !a.target.is_empty() { a.target.clone() } else { a.id.clone() })
                    .unwrap_or_else(|| id.clone());
                util::thread("launch-admin", move || {
                    if !apps::run_as_admin(&target) {
                        apps::launch(&id, true);
                    }
                });
            }
            Act::OpenAppLocation(id) => {
                self.expect();
                self.close(false);
                let target = self
                    .st
                    .app(&id)
                    .map(|a| {
                        if !a.target.is_empty() {
                            a.target.clone()
                        } else if !a.place.is_empty() {
                            a.place.clone()
                        } else {
                            a.id.clone()
                        }
                    })
                    .unwrap_or(id);
                util::thread("open-location", move || {
                    let _ = apps::open_location(&target);
                });
            }
            Act::NewWindow(id) => self.launch(id, false),
            Act::Pin(id) => {
                let mut v = self.st.pins().to_vec();
                if !v.contains(&id) {
                    v.push(id);
                }
                self.set(|c| c.bar.pins = Some(v));
                self.save();
            }
            Act::Unpin(id) => {
                let mut v = self.st.pins().to_vec();
                v.retain(|p| *p != id);
                self.set(|c| c.bar.pins = Some(v));
                self.save();
            }
            Act::StartPin(id, on) => {
                let mut v = crate::views::start::pinned(&self.st);
                v.retain(|p| *p != id);
                if on {
                    v.push(id);
                }
                self.set(|c| c.bar.start_pins = Some(v));
            }
            Act::Uninstall(id) => {
                self.expect();
                self.close(false);
                if let Some(a) = self.st.app(&id).cloned() {
                    if matches!(a.remove, Remove::Package(_)) {
                        self.say(&tr("Uninstalling {}").replace("{}", &a.name), "");
                    }
                    jobs::uninstall(&self.link, a);
                }
            }
            Act::OpenUninstall { id, force } => {
                let app = self.st.app(&id).cloned().unwrap_or_else(|| apps::App {
                    id: id.clone(),
                    name: self.st.app_name(&id),
                    target: if id.contains(":\\") { id.clone() } else { String::new() },
                    place: String::new(),
                    remove: Remove::No,
                    hidden_by_default: false,
                });
                self.st.uninstall = Some(UninstallState {
                    app_id: app.id.clone(),
                    app_name: app.name.clone(),
                    force,
                    recycle_bin: true,
                    plan: None,
                    stage: lumo_platform::uninstall::UninstallStage::Inspecting,
                    detail: tr("Scanning installed files and leftovers…").into(),
                    report: None,
                    inspecting: true,
                    running: false,
                });
                self.open(What::Uninstall, Some(at.monitor), None);
                lumo_platform::uninstall::inspect_async(app, self.link.post(crate::jobs::Msg::Uninstall));
            }
            Act::UninstallToggleForce => {
                if let Some(u) = self.st.uninstall.as_mut().filter(|u| !u.running && u.report.is_none()) {
                    u.force ^= true;
                    self.dirty |= topic::VIEW;
                }
            }
            Act::UninstallToggleRecycle => {
                if let Some(u) = self.st.uninstall.as_mut().filter(|u| !u.running && u.report.is_none()) {
                    u.recycle_bin ^= true;
                    self.dirty |= topic::VIEW;
                }
            }
            Act::UninstallToggleRemnant(idx) => {
                if let Some(u) = self.st.uninstall.as_mut().filter(|u| !u.running && u.report.is_none()) {
                    if let Some(plan) = u.plan.as_mut() {
                        if let Some(r) = plan.remnants.get_mut(idx) {
                            r.selected ^= true;
                            self.dirty |= topic::VIEW;
                        }
                    }
                }
            }
            Act::UninstallRun => {
                let job = self.st.uninstall.as_mut().and_then(|u| {
                    if u.running || u.inspecting {
                        return None;
                    }
                    let plan = u.plan.as_ref()?;
                    if plan.is_protected {
                        return None;
                    }
                    let needs_elevation = plan.needs_elevation || plan.remnants.iter().any(|r| r.selected && r.needs_elevation);
                    let job = lumo_platform::uninstall::UninstallJob {
                        app_id: plan.app_id.clone(),
                        app_name: plan.app_name.clone(),
                        remove: plan.remove.clone(),
                        quiet_command: plan.quiet_command.clone(),
                        force: u.force,
                        recycle_bin: u.recycle_bin,
                        locking_pids: plan.locking_procs.iter().map(|p| p.pid).collect(),
                        remnants: plan.remnants.clone(),
                        needs_elevation,
                    };
                    u.running = true;
                    u.report = None;
                    u.stage = lumo_platform::uninstall::UninstallStage::ClosingProcesses;
                    u.detail = tr("Preparing uninstall…").into();
                    Some(job)
                });
                if let Some(job) = job {
                    lumo_platform::uninstall::run_uninstall_async(job, self.link.post(crate::jobs::Msg::Uninstall));
                    self.dirty |= topic::VIEW;
                }
            }
            Act::UninstallClose => {
                if self.st.uninstall.as_ref().is_none_or(|u| !u.running) {
                    self.st.uninstall = None;
                }
                self.close(true);
            }
            Act::HideApp(id) => self.set(|c| c.bar.hidden_apps.push(id)),
            Act::ChooseIcon(id) => {
                self.close(false);
                jobs::choose_icon(&self.link, id);
            }
            Act::ResetIcon(id) => self.set(|c| {
                c.bar.icons.remove(&id);
            }),
            Act::CloseApp(id) => {
                for h in self.windows_of(&id, at.monitor) {
                    self.animate_app_window(&id, h, at.monitor, false);
                    wins::close(h);
                }
            }
            Act::EndTask(id) => {
                let mut pids: Vec<u32> = self.st.wins.iter().filter(|w| self.st.owner.get(&w.hwnd) == Some(&id)).map(|w| w.pid).collect();
                pids.sort_unstable();
                pids.dedup();
                let failed = pids.into_iter().filter(|p| !wins::end_task(*p)).count();
                if failed > 0 {
                    self.say(tr("Windows did not allow it"), &self.st.app_name(&id));
                }
            }
            Act::EndProcess(pid) => {
                if !wins::end_task(pid) {
                    self.say(tr("Windows did not allow it"), "");
                } else if let Some((letter, apps)) = self.st.usb_locked.as_mut() {
                    apps.retain(|a| a.pid != pid);
                    if apps.is_empty() {
                        let drv = *letter;
                        self.st.usb_locked = None;
                        self.st.usb_ejecting = Some(drv);
                        jobs::usb_eject(&self.link, drv);
                    }
                    self.dirty |= topic::VIEW;
                }
            }
            Act::Window(h) => {
                let was_min = self.st.wins.iter().any(|x| x.hwnd == h && x.minimized);
                let owner = was_min.then(|| self.st.owner.get(&h).cloned()).flatten();
                let mon = self.st.wins.iter().find(|x| x.hwnd == h).map(|x| x.monitor).unwrap_or(at.monitor);
                self.close(false);
                if let Some(id) = owner {
                    self.animate_app_window(&id, h, mon, true);
                    self.poke(&id, Poke::Hop(STEP));
                }
                wins::activate(h);
            }
            Act::ShowDesktop => self.show_desktop(),
            Act::CloseWindow(h) => {
                if let Some(id) = self.st.owner.get(&h).cloned() {
                    let mon = self.st.wins.iter().find(|x| x.hwnd == h).map(|x| x.monitor).unwrap_or(at.monitor);
                    self.animate_app_window(&id, h, mon, false);
                }
                wins::close(h);
                self.st.wins.retain(|x| x.hwnd != h);
                self.st.switch.retain(|x| *x != h);
                self.switch_all.retain(|x| *x != h);
                self.st.selected = self.st.selected.min(self.st.switch.len().saturating_sub(1));
                self.dirty |= topic::ALL;
                self.after(Tick::Windows, 200);
            }

            Act::Media(c) => {
                if c == media::Cmd::Toggle {
                    // Do not wait for the player to answer.
                    if let Some(t) = &mut self.st.track {
                        (t.position, t.at, t.playing) = (t.now(), Instant::now(), !t.playing);
                        self.dirty |= topic::MEDIA;
                    }
                }
                let _ = self.to.media.send(c);
            }
            Act::ToggleLyrics => {
                self.st.lyrics_open ^= true;
                if self.st.lyrics_open {
                    self.request_lyrics();
                } else {
                    self.cancel(Tick::Lyrics);
                }
                self.dirty |= topic::MEDIA | topic::VIEW;
            }
            Act::SeekTo(secs) => {
                let target = secs.max(0.0);
                if let Some(t) = &mut self.st.track {
                    let clamped = if t.duration > 0.0 { target.min(t.duration) } else { target };
                    (t.position, t.at) = (clamped, Instant::now());
                    if let Some(l) = &self.st.lyrics {
                        self.st.lyrics_line = l.active_line(clamped);
                    }
                    let _ = self.to.media.send(media::Cmd::Seek(clamped));
                    self.dirty |= topic::MEDIA;
                }
            }
            Act::ActivityCycle(dir) => self.cycle_activity(dir, at.monitor),
            Act::SelectActivity(pick) => self.select_activity(pick, at.monitor),
            Act::OpenMediaApp => {
                if let Some(t) = self.st.track.clone() {
                    self.expect();
                    self.close(false);
                    util::thread("open-media-app", move || {
                        let _ = wins::activate_media_app(&t.app, &t.title);
                    });
                }
            }
            Act::Timer(s) => self.timer(s, false),
            Act::Focus => self.timer(self.st.cfg.home.focus_minutes * 60, true),
            Act::TimerAdjust(delta_mins) => {
                let delta_secs = delta_mins as i64 * 60;
                if let Some(t) = &mut self.st.timer {
                    let cur = t.left().as_secs() as i64;
                    let next = (cur + delta_secs).clamp(60, 240 * 60);
                    t.total = t.total.max(next);
                    if let Some(p) = &mut t.paused {
                        *p = Duration::from_secs(next as u64);
                    } else {
                        t.ends = Instant::now() + Duration::from_secs(next as u64);
                    }
                    self.dirty |= topic::TIMER | topic::PILL | topic::VIEW;
                } else {
                    let next_mins = (self.st.cfg.home.focus_minutes + delta_mins as i64).clamp(1, 240);
                    self.set(|c| c.home.focus_minutes = next_mins);
                    self.dirty |= topic::TIMER | topic::VIEW;
                }
            }
            Act::TimerPause => {
                if let Some(t) = &mut self.st.timer {
                    match t.paused.take() {
                        Some(left) => t.ends = Instant::now() + left,
                        None => t.paused = Some(t.left()),
                    }
                }
                self.cancel(Tick::Second);
                self.dirty |= topic::TIMER;
            }
            Act::TimerStop | Act::TimerCancel | Act::TimerReset => {
                self.st.timer = None;
                self.st.timer_expanded = false;
                self.st.timer_presets_open = false;
                self.st.home_focus = HomeFocus::None;
                self.set_home_split(0.50);
                self.cancel(Tick::Second);
                self.cancel(Tick::HomeLeave);
                self.dirty |= topic::TIMER | topic::PILL | topic::VIEW;
            }

            Act::Tab(t) => {
                self.set_field(None);
                self.st.tab = t;
                self.dirty |= topic::VIEW;
            }
            Act::HomeDrawer(d) => {
                self.set_field(None);
                let home_open = self.panel() == Some(&What::Home);
                if !home_open {
                    self.open(What::Home, Some(at.monitor), None);
                    self.st.home_drawer = d;
                } else {
                    self.st.home_drawer = if self.st.home_drawer == d { None } else { d };
                }
                if let Some(t) = self.st.home_drawer {
                    self.st.tab = t;
                }
                self.dirty |= topic::VIEW;
            }
            Act::Calc(k) | Act::CalcKey(k) => {
                match k.as_str() {
                    "C" => {
                        self.st.calc_expr.clear();
                        self.st.calc_result.clear();
                    }
                    "B" => {
                        self.st.calc_expr.pop();
                        self.st.calc_result = lumo_core::calc::eval_live(&self.st.calc_expr, false).map(lumo_core::calc::show).unwrap_or_default();
                    }
                    "+/-" => {
                        if self.st.calc_expr.starts_with('-') {
                            self.st.calc_expr.remove(0);
                        } else if !self.st.calc_expr.is_empty() {
                            self.st.calc_expr.insert(0, '-');
                        }
                        self.st.calc_result = lumo_core::calc::eval_live(&self.st.calc_expr, false).map(lumo_core::calc::show).unwrap_or_default();
                    }
                    "()" => {
                        let opens = self.st.calc_expr.chars().filter(|&c| c == '(').count();
                        let closes = self.st.calc_expr.chars().filter(|&c| c == ')').count();
                        let last_val = self.st.calc_expr.chars().last().is_some_and(|c| c.is_ascii_digit() || c == ')' || c == '%');
                        self.st.calc_expr.push(if opens > closes && last_val { ')' } else { '(' });
                        self.st.calc_result = lumo_core::calc::eval_live(&self.st.calc_expr, false).map(lumo_core::calc::show).unwrap_or_default();
                    }
                    "=" => {
                        if let Some(v) = lumo_core::calc::eval_live(&self.st.calc_expr, false) {
                            self.st.calc_expr = lumo_core::calc::show(v);
                            self.st.calc_result.clear();
                        }
                    }
                    "COPY" => {
                        let out = if !self.st.calc_result.is_empty() { self.st.calc_result.clone() } else { self.st.calc_expr.clone() };
                        if !out.is_empty() && self.copy(&out) {
                            self.say(tr("Copied"), &out);
                        }
                    }
                    s => {
                        self.st.calc_expr.push_str(s);
                        self.st.calc_result = lumo_core::calc::eval_live(&self.st.calc_expr, false).map(lumo_core::calc::show).unwrap_or_default();
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Act::CalcCopy => {
                let out = if !self.st.calc_result.is_empty() { self.st.calc_result.clone() } else { self.st.calc_expr.clone() };
                if !out.is_empty() && self.copy(&out) {
                    self.say(tr("Copied"), &out);
                }
            }
            Act::ConvertPreset(kind) => {
                self.st.convert_preset.select(kind);
                let (from, to) = self.st.convert_preset.units();
                self.st.convert_cat = from.category();
                self.st.convert_from = from;
                self.st.convert_to = to;
                self.dirty |= topic::VIEW;
            }
            Act::ConvertCat(cat) => {
                let (from, to) = cat.default_pair();
                self.st.convert_cat = cat;
                self.st.convert_from = from;
                self.st.convert_to = to;
                self.dirty |= topic::VIEW;
            }
            Act::ConvertUnit { from, unit } => {
                if from {
                    if self.st.convert_to == unit {
                        self.st.convert_to = self.st.convert_from;
                    }
                    self.st.convert_from = unit;
                } else {
                    if self.st.convert_from == unit {
                        self.st.convert_from = self.st.convert_to;
                    }
                    self.st.convert_to = unit;
                }
                self.st.convert_cat = unit.category();
                self.dirty |= topic::VIEW;
            }
            Act::ConvertSwap => {
                std::mem::swap(&mut self.st.convert_from, &mut self.st.convert_to);
                self.st.convert_preset.reversed ^= true;
                self.dirty |= topic::VIEW;
            }
            Act::ConvertInput(val) => {
                self.st.drafts.insert(Field::Convert, TextBox::new(&val));
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Act::ConvertCopy => {
                let out = if self.panel() == Some(&What::Convert) {
                    let raw = self.st.draft(Field::Convert).trim();
                    let val = raw.replace(',', ".").parse::<f64>().unwrap_or(1.0);
                    self.st
                        .convert_from
                        .convert(val, self.st.convert_to)
                        .map(|r| format!("{} {}", lumo_core::convert::format_num(r), self.st.convert_to.symbol()))
                } else {
                    lumo_core::convert::eval_with_preset(self.st.draft(Field::Convert), self.st.convert_preset).map(|r| r.rhs())
                };
                if let Some(out) = out {
                    if self.copy(&out) {
                        self.say(tr("Copied"), &out);
                    }
                }
            }
            Act::DiskRefresh => {
                if !self.st.disk_loading {
                    self.st.disk_loading = true;
                    self.st.disk_report = None;
                    crate::jobs::disk_summary(&self.link);
                    self.dirty |= topic::VIEW;
                }
            }
            Act::DiskToggle(kind) => {
                if !self.st.disk_selected.remove(&kind) {
                    self.st.disk_selected.insert(kind);
                    self.st.disk_target_selected.insert(kind.id().to_string());
                } else {
                    self.st.disk_target_selected.remove(kind.id());
                }
                self.dirty |= topic::VIEW;
            }
            Act::DiskClean => {
                if !self.st.disk_cleaning && !self.st.disk_selected.is_empty() {
                    let kinds: Vec<_> = self.st.disk_selected.iter().copied().collect();
                    self.st.disk_cleaning = true;
                    self.st.disk_report = None;
                    self.st.disk_clean_result = None;
                    crate::jobs::disk_clean(&self.link, kinds);
                    self.dirty |= topic::VIEW;
                }
            }
            Act::DiskSetMode(mode) => {
                if self.st.disk_mode != mode {
                    self.st.disk_mode = mode;
                    self.dirty |= topic::VIEW;
                }
            }
            Act::DiskToggleTarget(id) => {
                if !self.st.disk_target_selected.remove(&id) {
                    self.st.disk_target_selected.insert(id.clone());
                    if let Some(kind) = lumo_platform::disk::CleanupKind::from_id(&id) {
                        self.st.disk_selected.insert(kind);
                    }
                } else if let Some(kind) = lumo_platform::disk::CleanupKind::from_id(&id) {
                    self.st.disk_selected.remove(&kind);
                }
                self.dirty |= topic::VIEW;
            }
            Act::DiskSelectAll(all) => {
                let want_deep = self.st.disk_mode == DiskMode::Deep;
                let matching: Vec<(String, lumo_platform::disk::CleanupKind)> = if self.st.disk_targets.is_empty() {
                    lumo_platform::disk::CleanupKind::ALL
                        .into_iter()
                        .filter(|k| k.is_deep() == want_deep)
                        .map(|k| (k.id().to_string(), k))
                        .collect()
                } else {
                    self.st.disk_targets
                        .iter()
                        .filter(|t| t.deep == want_deep)
                        .map(|t| (t.id.clone(), t.kind))
                        .collect()
                };
                for (id, kind) in matching {
                    if all {
                        self.st.disk_target_selected.insert(id);
                        self.st.disk_selected.insert(kind);
                    } else {
                        self.st.disk_target_selected.remove(&id);
                        self.st.disk_selected.remove(&kind);
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Act::DiskCleanSelected => {
                if !self.st.disk_cleaning && !self.st.disk_target_selected.is_empty() {
                    let ids: Vec<String> = self.st.disk_target_selected.iter().cloned().collect();
                    self.st.disk_cleaning = true;
                    self.st.disk_clean_progress = 0.0;
                    self.st.disk_clean_label = tr("Cleaning…").into();
                    self.st.disk_clean_result = None;
                    self.st.disk_report = None;
                    crate::jobs::disk_clean_targets(&self.link, ids);
                    self.dirty |= topic::VIEW;
                }
            }
            Act::DiskRescan => {
                if !self.st.disk_loading {
                    self.st.disk_loading = true;
                    self.st.disk_clean_result = None;
                    self.animate_disk_reveal();
                    crate::jobs::disk_scan_all(&self.link, true);
                    self.dirty |= topic::VIEW;
                }
            }
            Act::ShortcutStartCapture(cmd) => {
                self.st.capturing_shortcut = Some(cmd);
                lumo_platform::keys::CAPTURING.store(true, std::sync::atomic::Ordering::Relaxed);
                self.sync_custom_shortcuts();
                self.dirty |= topic::VIEW;
            }
            Act::ShortcutCancelCapture => {
                self.st.capturing_shortcut = None;
                lumo_platform::keys::CAPTURING.store(false, std::sync::atomic::Ordering::Relaxed);
                self.dirty |= topic::VIEW;
            }
            Act::ShortcutClear(cmd) => {
                if self.st.capturing_shortcut == Some(cmd) {
                    self.st.capturing_shortcut = None;
                    lumo_platform::keys::CAPTURING.store(false, std::sync::atomic::Ordering::Relaxed);
                }
                self.set(|c| c.keys.commands.set(cmd, lumo_core::config::KeyBinding::disabled()));
                self.sync_custom_shortcuts();
            }
            Act::ShortcutResetAll => {
                self.st.capturing_shortcut = None;
                lumo_platform::keys::CAPTURING.store(false, std::sync::atomic::Ordering::Relaxed);
                self.set(|c| c.keys.commands.reset_all());
                self.sync_custom_shortcuts();
            }
            Act::BarGroupOpen(gid) => {
                if self.st.cfg.bar.group_open == lumo_core::config::GroupOpen::Inline {
                    self.st.expanded_bar_group = if self.st.expanded_bar_group.as_deref() == Some(gid.as_str()) {
                        None
                    } else {
                        Some(gid)
                    };
                    self.dirty |= topic::APPS | topic::VIEW;
                } else {
                    let target = What::BarGroup(gid);
                    if self.is_open(&target, at.monitor) {
                        self.close(true);
                    } else {
                        self.st.editing_bar_group = None;
                        self.open(target, Some(at.monitor), Some(at.from));
                    }
                }
            }
            Act::BarGroupEdit(gid) => {
                self.st.editing_bar_group = gid;
                self.dirty |= topic::VIEW;
            }
            Act::BarGroupToggleApp(gid, app_id) => {
                let mut emptied = false;
                self.set(|c| {
                    if let Some(pos) = c.bar.bar_groups.iter().position(|g| g.id == gid) {
                        if let Some(idx) = c.bar.bar_groups[pos].apps.iter().position(|a| a.eq_ignore_ascii_case(&app_id)) {
                            c.bar.bar_groups[pos].apps.remove(idx);
                            if c.bar.bar_groups[pos].apps.is_empty() {
                                c.bar.bar_groups.remove(pos);
                                emptied = true;
                            }
                        } else {
                            for other in &mut c.bar.bar_groups {
                                other.apps.retain(|a| !a.eq_ignore_ascii_case(&app_id));
                            }
                            if let Some(g) = c.bar.bar_groups.iter_mut().find(|g| g.id == gid) {
                                g.apps.push(app_id.clone());
                            }
                            c.bar.bar_groups.retain(|g| !g.apps.is_empty());
                        }
                    }
                });
                if emptied {
                    if self.st.expanded_bar_group.as_deref() == Some(gid.as_str()) {
                        self.st.expanded_bar_group = None;
                    }
                    if self.st.editing_bar_group.as_deref() == Some(gid.as_str()) {
                        self.st.editing_bar_group = None;
                    }
                    if self.panel() == Some(&What::BarGroup(gid)) {
                        self.close(true);
                    }
                }
                self.save();
            }
            Act::BarGroupUngroup(gid) => {
                if self.st.expanded_bar_group.as_deref() == Some(gid.as_str()) {
                    self.st.expanded_bar_group = None;
                }
                if self.st.editing_bar_group.as_deref() == Some(gid.as_str()) {
                    self.st.editing_bar_group = None;
                }
                if self.panel() == Some(&What::BarGroup(gid.clone())) {
                    self.close(true);
                }
                self.set(|c| {
                    c.bar.bar_groups.retain(|g| g.id != gid);
                });
                self.save();
            }
            Act::BarGroupCreate(dragged, target) => {
                if dragged.eq_ignore_ascii_case(&target) || dragged.is_empty() || target.is_empty() {
                    return;
                }
                self.set(|c| {
                    // Remove `dragged` from any previous group first.
                    for g in &mut c.bar.bar_groups {
                        g.apps.retain(|a| !a.eq_ignore_ascii_case(&dragged));
                    }
                    c.bar.bar_groups.retain(|g| !g.apps.is_empty());
                    // If `target` is an existing group ID or an app already inside a group, join it.
                    if let Some(g) = c
                        .bar
                        .bar_groups
                        .iter_mut()
                        .find(|g| g.id == target || g.apps.iter().any(|a| a.eq_ignore_ascii_case(&target)))
                    {
                        if !g.apps.iter().any(|a| a.eq_ignore_ascii_case(&dragged)) {
                            g.apps.push(dragged.clone());
                        }
                    } else {
                        let id = format!("bgrp-{}", util::now());
                        let name = format!("{} {}", tr("Group"), c.bar.bar_groups.len() + 1);
                        c.bar.bar_groups.push(lumo_core::config::BarGroup {
                            id,
                            name,
                            apps: vec![target.clone(), dragged.clone()],
                        });
                    }
                });
                self.save();
            }
            Act::BarGroupRename(gid, name) => {
                let clean = name.trim().to_string();
                if !clean.is_empty() {
                    self.set(|c| {
                        if let Some(g) = c.bar.bar_groups.iter_mut().find(|g| g.id == gid) {
                            g.name = clean;
                        }
                    });
                    self.save();
                }
            }
            Act::SetIslandEdge(island, edge) => {
                self.set(|c| c.bar.set_island_edge(island, edge));
            }
            Act::CalcSetMode(mode) => {
                if self.st.calc_mode != mode {
                    self.st.calc_mode = mode;
                    if mode == CalcMode::Convert {
                        if self.st.draft(Field::Convert).trim().is_empty() {
                            self.st.drafts.insert(Field::Convert, TextBox::new("1"));
                        }
                        self.set_field(Some(Field::Convert));
                    } else if self.st.field == Some(Field::Convert) {
                        self.set_field(None);
                    }
                    self.dirty |= topic::VIEW | topic::EDIT;
                }
            }
            Act::SetCursorStyle(style) => {
                self.set(|c| c.cursors.style = style);
            }
            Act::ToggleCursorProblem => {
                self.set(|c| c.cursors.cursor_problem ^= true);
            }
            Act::BrightnessStep(delta) => {
                let target_mon = self
                    .st
                    .screens
                    .iter()
                    .find(|s| s.monitor == at.monitor)
                    .or_else(|| self.st.screens.first())
                    .map(|s| (s.monitor, s.level));
                let cur = target_mon.map(|(_, l)| l).or_else(power::panel_brightness).unwrap_or(0.5);
                let next = (cur + delta).clamp(0.0, 1.0);
                if let Some((mon, _)) = target_mon {
                    for s in self.st.screens.iter_mut().filter(|s| s.monitor == mon) {
                        s.level = next;
                    }
                    power::set_brightness(mon, next);
                } else {
                    power::set_brightness(at.monitor, next);
                }
                self.brightness_shown(next);
            }
            Act::SettingsTabScroll(delta) => {
                let panel_h = self
                    .screens
                    .iter()
                    .find_map(|s| s.surface(Slot::Pop).filter(|sf| matches!(sf.what, What::Settings(_))).map(|sf| sf.rect.h))
                    .unwrap_or(crate::views::settings::H);
                let max_s = crate::views::settings::nav_max_scroll(panel_h);
                let next = (self.st.settings_tab_scroll + delta).clamp(0.0, max_s);
                self.st.settings_tab_scroll = next;
                self.st.settings_tab_scroll_target = next;
                self.dirty |= topic::VIEW;
            }
            Act::QuickPage(page) => {
                let next = page % 2;
                if next != self.st.quick_page {
                    self.st.page_swipe_dir = if next > self.st.quick_page { 1 } else { -1 };
                    self.st.quick_page = next;
                    self.dirty |= topic::VIEW;
                }
            }
            Act::SearchSelect(i) => {
                let clamped = i.min(self.st.results.len().saturating_sub(1));
                self.st.selected = clamped;
                self.st.search_selected = clamped;
                self.dirty |= topic::SEARCH | topic::VIEW;
            }
            Act::StartPage(p) => {
                if p != self.st.start_page {
                    self.st.page_swipe_dir = if p > self.st.start_page { 1 } else { -1 };
                    self.st.start_page = p;
                    self.dirty |= topic::VIEW;
                }
            }
            Act::StartDropApp { app_id, from_group, target } => {
                self.apply_start_drop(app_id, from_group, target);
            }
            Act::OpenSwitcher => {
                if self.panel() == Some(&What::Switcher) {
                    self.close(true);
                } else {
                    self.windows();
                    self.switch_all = self.st.wins.iter().map(|w| w.hwnd).collect();
                    self.st.switch = self.switch_all.clone();
                    self.st.selected = if self.st.switch.len() > 1 { 1 } else { 0 };
                    self.st.drafts.remove(&Field::Filter);
                    self.open(What::Switcher, Some(at.monitor), None);
                }
            }
            Act::NoteNew => {
                self.sync_active_note();
                let next_id = self.st.quick_notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
                let note = QuickNote { id: next_id, title: String::new(), body: String::new(), updated: util::now() };
                self.st.quick_notes.insert(0, note);
                self.st.active_note = Some(next_id);
                self.load_note_drafts();
                self.set_field(Some(Field::NoteTitle));
                self.notes_changed();
            }
            Act::NoteSelect(id) => {
                self.sync_active_note();
                if self.st.quick_notes.iter().any(|n| n.id == id) {
                    self.st.active_note = Some(id);
                    self.load_note_drafts();
                    self.dirty |= topic::VIEW | topic::EDIT;
                }
            }
            Act::NoteRemove(id) => {
                if let Some(pos) = self.st.quick_notes.iter().position(|n| n.id == id) {
                    let removed = self.st.quick_notes.remove(pos);
                    self.arm_undo(UndoKind::Note(removed), tr("Note deleted"));
                }
                if self.st.active_note == Some(id) {
                    self.st.active_note = self.st.quick_notes.first().map(|n| n.id);
                    self.load_note_drafts();
                }
                self.notes_changed();
            }
            Act::NoteCopy(id) => {
                self.sync_active_note();
                if let Some((title, out)) = self.st.quick_notes.iter().find(|n| n.id == id).map(|n| {
                    let out = match (n.title.trim(), n.body.trim()) {
                        ("", b) => b.to_string(),
                        (t, "") => t.to_string(),
                        (t, b) => format!("{t}\n\n{b}"),
                    };
                    (n.title.trim().to_string(), out)
                }) {
                    if !out.is_empty() && self.copy(&out) {
                        self.say(tr("Copied"), &title);
                    }
                }
            }
            Act::LookStep(delta) => {
                let all = lumo_core::config::PanelLook::ALL;
                let cur = all.iter().position(|x| *x == self.st.cfg.look.panel_look).unwrap_or(0) as i32;
                let next = all[(cur + delta).rem_euclid(all.len() as i32) as usize];
                self.st.look_dir = delta.signum() as i8;
                self.set(|c| c.look.panel_look = next);
            }
            Act::ToggleMicMute => {
                self.st.sound.mic_muted ^= true;
                self.st.call_levels.mic_muted = self.st.sound.mic_muted;
                let _ = self.to.audio.send(audio::Cmd::ToggleMicMute);
                self.dirty |= topic::SOUND | topic::PRIVACY | topic::PILL;
            }
            Act::ToggleCallMute => {
                self.st.sound.call_muted ^= true;
                self.st.call_levels.call_muted = self.st.sound.call_muted;
                let _ = self.to.audio.send(audio::Cmd::ToggleCallMute);
                self.dirty |= topic::SOUND | topic::PRIVACY | topic::PILL;
            }
            Act::InputDevice(id) => {
                self.st.sound.input_device.clone_from(&id);
                let _ = self.to.audio.send(audio::Cmd::InputDevice(id));
                self.dirty |= topic::SOUND | topic::PRIVACY;
            }
            Act::CallOpenApp => {
                if let Some(call) = self.st.active_live().cloned() {
                    self.close(false);
                    if !call.info.key.starts_with("demo:") {
                        let act = call.activity.clone();
                        let fallback_key = call.info.key.clone();
                        let fallback_hwnd = self
                            .st
                            .wins
                            .iter()
                            .find(|w| (act.pid != 0 && w.pid == act.pid) || w.exe.eq_ignore_ascii_case(&fallback_key) || w.aumid.eq_ignore_ascii_case(&fallback_key))
                            .map(|w| w.hwnd);
                        util::thread("call-open", move || {
                            if !lumo_platform::privacy::open_activity(&act) {
                                if let Some(h) = fallback_hwnd {
                                    wins::activate(h);
                                }
                            }
                        });
                    }
                }
            }
            Act::CallHangUp => {
                let target_key = self.st.active_call().map(|c| c.activity.key.clone());
                let removed = if let Some(ref key) = target_key {
                    let pos = self.st.live_calls.iter().position(|c| c.activity.key.eq_ignore_ascii_case(key));
                    pos.map(|i| self.st.live_calls.remove(i)).or_else(|| self.st.live_call.take())
                } else {
                    self.st.live_call.take()
                };
                if let Some(call) = removed {
                    self.st.call_levels = Default::default();
                    if call.demo_until.is_none() {
                        self.st.call_cooldown = Some((call.activity.key.clone(), call.activity.pid, Instant::now() + Duration::from_millis(5000)));
                        let act = call.activity.clone();
                        util::thread("call-hangup", move || {
                            let _ = lumo_platform::privacy::hang_up(&act);
                        });
                    }
                }
                self.st.sync_focused_call();
                if self.panel() == Some(&What::Call) && self.st.active_live().is_none() {
                    self.close(false);
                }
                self.dirty |= topic::PRIVACY | topic::PILL | topic::VIEW;
            }
            Act::StopRecording => {
                if let Some(rec) = self.native_recorder.take() {
                    util::thread("rec-stop", move || {
                        rec.stop();
                    });
                    self.st.native_recording = None;
                    if self.st.live_recording.as_ref().is_some_and(|r| r.activity.key == "lumo:native-recording") {
                        self.st.live_recording = None;
                    }
                } else if let Some(rec) = self.st.live_recording.clone() {
                    if rec.demo_until.is_some() {
                        self.st.live_recording = None;
                    } else {
                        let act = rec.activity.clone();
                        util::thread("rec-stop", move || {
                            let _ = lumo_platform::privacy::stop_recording(&act);
                        });
                    }
                }
                if self.panel() == Some(&What::Call) && self.st.active_call().is_none() {
                    self.close(false);
                }
                self.dirty |= topic::PRIVACY | topic::PILL | topic::VIEW;
            }
            Act::ToggleRecordPause => {
                if let Some(ref rec) = self.native_recorder {
                    let paused = rec.toggle_pause();
                    let now = Instant::now();
                    if let Some(ref mut nr) = self.st.native_recording {
                        if paused && !nr.paused {
                            nr.paused = true;
                            nr.paused_at = Some(now);
                        } else if !paused && nr.paused {
                            if let Some(at) = nr.paused_at.take() {
                                nr.paused_total += now.saturating_duration_since(at);
                            }
                            nr.paused = false;
                        }
                    }
                    if let Some(ref mut lr) = self.st.live_recording {
                        if lr.activity.key == "lumo:native-recording" {
                            lr.info.detail = if paused { tr("Paused").into() } else { tr("Recording screen").into() };
                        }
                    }
                    self.dirty |= topic::PRIVACY | topic::PILL | topic::VIEW;
                }
            }
            Act::StartCapture(mode) => self.start_capture(mode),
            Act::CallDismiss => {
                if self.st.activity_pill() == Some(ActivityPill::Recording) {
                    if let Some(rec) = &mut self.st.live_recording {
                        if rec.demo_until.is_some() {
                            self.st.live_recording = None;
                        } else {
                            rec.dismissed = true;
                        }
                    }
                } else if let Some(key) = self.st.active_call().map(|c| c.activity.key.clone()) {
                    if let Some(pos) = self.st.live_calls.iter().position(|c| c.activity.key.eq_ignore_ascii_case(&key)) {
                        if self.st.live_calls[pos].demo_until.is_some() {
                            self.st.live_calls.remove(pos);
                        } else {
                            self.st.live_calls[pos].dismissed = true;
                        }
                    }
                    self.st.sync_focused_call();
                } else if let Some(call) = &mut self.st.live_call {
                    if call.demo_until.is_some() {
                        self.st.live_call = None;
                    } else {
                        call.dismissed = true;
                    }
                } else if let Some(rec) = &mut self.st.live_recording {
                    if rec.demo_until.is_some() {
                        self.st.live_recording = None;
                    } else {
                        rec.dismissed = true;
                    }
                }
                if self.panel() == Some(&What::Call) && self.st.active_live().is_none() {
                    self.close(false);
                }
                self.dirty |= topic::PRIVACY | topic::PILL | topic::VIEW;
            }
            Act::PreviewToast => {
                self.demo_toast_seq = self.demo_toast_seq.wrapping_add(1);
                let (id, app, title, body) = match self.demo_toast_seq % 3 {
                    1 => (9001, "WhatsApp", "Maya", "Are we still on for lunch at 12:30?"),
                    2 => (9003, "ZapFast", "Jorge", "Sent the updated build link — looks super clean."),
                    _ => (9004, "Mail", "Olek Kowal", "Design review starts in 10 minutes."),
                };
                let n = notify::Note {
                    id,
                    app: app.into(),
                    aumid: app.into(),
                    title: title.into(),
                    body: body.into(),
                    at: util::now(),
                    face: None,
                    link: None,
                };
                self.enqueue_toast(Toast::new(n, Duration::from_secs(self.st.cfg.alerts.seconds as u64), To::Sender), false);
            }
            Act::PreviewCall => {
                let now = Instant::now();
                let info = lumo_core::live::CallInfo {
                    key: "demo:xbox-party".into(),
                    app: "Xbox Party Chat Host".into(),
                    detail: tr("Squad Party · 3 players").into(),
                    kind: lumo_core::live::CallKind::Party,
                    color: lumo_core::color::rgb(0x22c55e),
                    camera: false,
                };
                let activity = lumo_platform::privacy::Activity {
                    key: "demo:xbox-party".into(),
                    icon_key: "Microsoft.XboxGamingOverlay".into(),
                    pid: 0,
                    exe: String::new(),
                    aumid: "Microsoft.XboxGamingOverlay".into(),
                    name: "Xbox Party Chat Host".into(),
                    kind: lumo_platform::privacy::ActivityKind::Party,
                    camera: false,
                    screen: false,
                };
                let demo = LiveCall { info, activity, started: now - Duration::from_secs(40), dismissed: false, demo_until: Some(now + Duration::from_secs(30)) };
                self.st.live_calls.retain(|c| c.activity.key != "demo:xbox-party");
                self.st.live_calls.push(demo);
                self.st.active_call_key = Some("demo:xbox-party".into());
                self.st.activity_focus = ActivityFocus::Call;
                self.st.sync_focused_call();
                self.st.call_levels = audio::CallLevels { you: 0.56, others: 0.42, mic_muted: self.st.sound.mic_muted, call_muted: self.st.sound.call_muted };
                self.dirty |= topic::PRIVACY | topic::PILL | topic::VIEW;
            }
            Act::PreviewRecording => {
                let now = Instant::now();
                let info = lumo_core::live::CallInfo {
                    key: "demo:recording".into(),
                    app: "Snipping Tool".into(),
                    detail: tr("Recording screen").into(),
                    kind: lumo_core::live::CallKind::Recording,
                    color: lumo_core::color::rgb(0xef4444),
                    camera: false,
                };
                let activity = lumo_platform::privacy::Activity {
                    key: "demo:recording".into(),
                    icon_key: "Microsoft.ScreenSketch_8wekyb3d8bbwe!App".into(),
                    pid: 0,
                    exe: String::new(),
                    aumid: "Microsoft.ScreenSketch_8wekyb3d8bbwe!App".into(),
                    name: "Snipping Tool".into(),
                    kind: lumo_platform::privacy::ActivityKind::Recording,
                    camera: false,
                    screen: true,
                };
                self.st.live_recording = Some(LiveCall { info, activity, started: now - Duration::from_secs(7), dismissed: false, demo_until: Some(now + Duration::from_secs(25)) });
                self.dirty |= topic::PRIVACY | topic::PILL | topic::VIEW;
            }
            Act::ToastNext => self.advance_toast(),
            Act::ShotCopy(id) => {
                if let Some(k) = self.st.stash.get(id).map(|i| i.kind.clone()) {
                    if self.put_stash(&k) {
                        self.drop_shot();
                        if self.st.toast.as_ref().is_some_and(|t| t.shot_id == Some(id)) {
                            self.advance_toast();
                        }
                    }
                }
            }
            Act::ShotSave(id) => {
                if let Some(path) = self.st.stash.get(id).and_then(|i| i.face()).map(str::to_string) {
                    self.drop_shot();
                    if self.st.toast.as_ref().is_some_and(|t| t.shot_id == Some(id)) {
                        self.advance_toast();
                    }
                    util::thread("open", move || util::reveal(&path));
                }
            }
            Act::ToggleStartAllApps => {
                self.st.start_all_apps ^= true;
                self.st.open_group = None;
                self.dirty |= topic::VIEW;
            }
            Act::ToggleStartEdit => {
                self.st.start_editing ^= true;
                if !self.st.start_editing {
                    self.set_field(None);
                }
                self.dirty |= topic::VIEW;
            }
            Act::GroupOpen(gid) => {
                self.st.open_group = gid.clone();
                if let Some(id) = gid.as_deref() {
                    self.trigger_group_pop(id.to_string());
                    if let Some(name) = self.st.group_by_id(id).map(|g| g.name.clone()) {
                        self.st.drafts.insert(Field::GroupName, TextBox::new(&name));
                    }
                } else if self.st.field == Some(Field::GroupName) {
                    self.set_field(None);
                }
                self.dirty |= topic::VIEW | topic::EDIT;
            }
            Act::GroupDelete(gid) => {
                if self.st.open_group.as_deref() == Some(gid.as_str()) {
                    self.st.open_group = None;
                    if self.st.field == Some(Field::GroupName) {
                        self.set_field(None);
                    }
                }
                self.set(|c| {
                    c.bar.start_groups.retain(|g| g.id != gid);
                });
                self.dirty |= topic::VIEW;
            }
            Act::GroupUngroup(gid) => {
                let mut pins = crate::views::start::pinned(&self.st);
                let mut groups = self.st.cfg.bar.start_groups.clone();
                if let Some(pos) = groups.iter().position(|g| g.id == gid) {
                    let restored = groups.remove(pos).apps;
                    for a in restored {
                        if !pins.contains(&a) {
                            pins.push(a);
                        }
                    }
                }
                if self.st.open_group.as_deref() == Some(gid.as_str()) {
                    self.st.open_group = None;
                    if self.st.field == Some(Field::GroupName) {
                        self.set_field(None);
                    }
                }
                self.set(|c| {
                    c.bar.start_pins = Some(pins);
                    c.bar.start_groups = groups;
                });
                self.dirty |= topic::VIEW;
            }
            Act::GroupRename(gid) => {
                if let Some(name) = self.st.group_by_id(&gid).map(|g| g.name.clone()) {
                    self.st.open_group = Some(gid);
                    self.st.start_editing = true;
                    self.st.drafts.insert(Field::GroupName, TextBox::new(&name));
                    self.set_field(Some(Field::GroupName));
                    self.dirty |= topic::VIEW | topic::EDIT;
                }
            }
            Act::GroupToggleApp(gid, app_id) => {
                let pop_id = gid.clone();
                self.set(|c| {
                    if let Some(g) = c.bar.start_groups.iter_mut().find(|g| g.id == gid) {
                        if let Some(pos) = g.apps.iter().position(|a| a == &app_id) {
                            g.apps.remove(pos);
                        } else {
                            g.apps.push(app_id);
                        }
                    }
                });
                self.trigger_group_pop(pop_id);
                self.dirty |= topic::VIEW;
            }
            Act::GroupRemoveApp(gid, app_id) => {
                self.apply_start_drop(app_id, Some(gid), StartDrop::PullOutOfGroup(String::new()));
            }
            Act::StartPinMove(idx, delta) => {
                let mut pins = crate::views::start::pinned(&self.st);
                let to = (idx as isize + delta).clamp(0, pins.len().saturating_sub(1) as isize) as usize;
                if idx < pins.len() && idx != to {
                    lumo_core::layout::move_item(&mut pins, idx, to);
                    self.set(|c| c.bar.start_pins = Some(pins));
                }
            }
            Act::OpenShot(id) => {
                let path = self.st.stash.get(id).and_then(|i| i.face()).map(str::to_string);
                self.drop_shot();
                if self.st.toast.as_ref().is_some_and(|t| t.shot_id == Some(id)) {
                    self.advance_toast();
                }
                if let Some(p) = path {
                    self.act(Act::Url(p), at);
                }
            }
            Act::HomeFocus(f) => {
                self.cancel(Tick::HomeLeave);
                self.st.home_focus = f;
                self.st.timer_expanded = f == HomeFocus::Timer || self.st.timer_presets_open;
                self.set_home_split(Self::home_split_target(f));
                self.dirty |= topic::VIEW | topic::TIMER;
            }
            Act::ToggleTimerPresets => {
                self.cancel(Tick::HomeLeave);
                self.st.timer_presets_open ^= true;
                self.st.timer_expanded = self.st.timer_presets_open;
                self.st.home_focus = if self.st.timer_presets_open { HomeFocus::Timer } else { HomeFocus::None };
                self.set_home_split(Self::home_split_target(self.st.home_focus));
                self.dirty |= topic::VIEW | topic::TIMER;
            }
            Act::TimerPreset(mins) => {
                let mins = mins.clamp(1, 240);
                self.cancel(Tick::HomeLeave);
                self.st.timer_expanded = false;
                self.st.timer_presets_open = false;
                self.st.home_focus = HomeFocus::None;
                self.set_home_split(0.50);
                self.set(|c| c.home.focus_minutes = mins);
                self.timer(mins * 60, false);
            }
            Act::ToggleBatterySaver => {
                let next = !self.st.battery.is_some_and(|b| b.saver);
                if let Some(b) = &mut self.st.battery {
                    b.saver = next;
                }
                self.dirty |= topic::POWER | topic::VIEW;
                util::thread("battery-saver", move || {
                    let _ = power::set_battery_saver(next);
                });
            }
            Act::ToggleNightLight => {
                let next = !self.st.night_light;
                self.st.night_light = next;
                self.dirty |= topic::POWER | topic::VIEW;
                util::thread("night-light-set", move || {
                    let _ = power::set_night_light(next);
                });
            }
            Act::OpenPowerSettings => {
                self.expect();
                self.close(false);
                util::thread("power-settings", || {
                    let _ = power::open_power_settings();
                });
            }
            Act::ToggleStartup(id) => {
                if let Some(item) = self.st.startup_apps.iter_mut().find(|s| s.id == id) {
                    let next = !item.enabled;
                    item.enabled = next;
                    let cloned = item.clone();
                    let link = self.link.clone();
                    self.dirty |= topic::STATS | topic::VIEW;
                    util::thread("startup-toggle", move || {
                        let _ = startup::set_enabled(&cloned, next);
                        // Always read back authoritative registry state without resetting scroll.
                        link.send(crate::jobs::Msg::StartupApps(startup::list_all(false)));
                    });
                }
            }
            Act::OpenStartupSettings => {
                self.expect();
                self.close(false);
                util::thread("startup-settings", || {
                    let _ = startup::open_startup_settings();
                });
            }
            Act::OpenTaskManager => {
                self.open(What::Tasks, Some(at.monitor), None);
            }
            Act::SpaceRun(idx) => self.run_space(idx, at.monitor),
            Act::SpaceEnd => self.end_space(),
            Act::SpaceEdit(idx) => {
                if let Some(sp) = self.st.cfg.spaces.items.get(idx).cloned() {
                    self.st.drafts.insert(Field::SpaceName, TextBox::new(&sp.name));
                    self.st.drafts.insert(Field::SpaceApp, TextBox::default());
                    self.st.space_draft = Some(sp);
                    self.st.space_draft_is_new = false;
                    self.open(What::EditSpace, Some(at.monitor), None);
                }
            }
            Act::SpaceNew => {
                let id = format!("space-{}", util::now());
                let sp = Space {
                    id,
                    name: String::new(),
                    icon: SpaceIcon::Work,
                    apps: vec![],
                    layout: SpaceLayout::Halves,
                    dnd: false,
                    all_at_once: true,
                    keep_open: true,
                };
                self.st.drafts.insert(Field::SpaceName, TextBox::default());
                self.st.drafts.insert(Field::SpaceApp, TextBox::default());
                self.st.space_draft = Some(sp);
                self.st.space_draft_is_new = true;
                self.open(What::EditSpace, Some(at.monitor), None);
            }
            Act::SpaceKeepOpen => {
                let snap = wins::snapshot_open_apps(Some(at.monitor));
                let mut apps = Vec::new();
                let mut seen = std::collections::HashSet::new();
                for w in snap {
                    let target = self
                        .st
                        .owner
                        .get(&w.hwnd)
                        .cloned()
                        .or_else(|| (!w.aumid.is_empty()).then_some(w.aumid.clone()))
                        .unwrap_or_else(|| w.exe.clone());
                    let key = lumo_core::tasks::canonical_path(&target);
                    if key.is_empty() || !seen.insert(key) {
                        continue;
                    }
                    let name = self.st.app_name(&target);
                    let bounds = w.bounds.map(|r| [r.x, r.y, r.w, r.h]);
                    apps.push(SpaceApp { target, name, bounds });
                }
                let layout = match apps.len() {
                    0 | 1 => SpaceLayout::Free,
                    2 => SpaceLayout::Halves,
                    3 => SpaceLayout::Thirds,
                    _ => SpaceLayout::Grid,
                };
                let sp = Space {
                    id: format!("space-{}", util::now()),
                    name: tr("My space").into(),
                    icon: SpaceIcon::Work,
                    apps,
                    layout,
                    dnd: false,
                    all_at_once: true,
                    keep_open: true,
                };
                self.st.drafts.insert(Field::SpaceName, TextBox::new(&sp.name));
                self.st.drafts.insert(Field::SpaceApp, TextBox::default());
                self.st.space_draft = Some(sp);
                self.st.space_draft_is_new = true;
                self.open(What::EditSpace, Some(at.monitor), None);
            }
            Act::SpaceAddTemplate(idx) => {
                if let Some((_, mut tpl)) = self.st.resolved_space_templates().into_iter().find(|(i, _)| *i == idx) {
                    tpl.id = format!("space-{}-{}", tpl.name.to_lowercase(), util::now());
                    self.set(|c| c.spaces.items.push(tpl));
                    self.dirty |= topic::VIEW;
                }
            }
            Act::SpaceDraftIcon(icon) => {
                if let Some(d) = &mut self.st.space_draft {
                    let prev_default = space_icon_name(d.icon);
                    let cur = d.name.trim().to_string();
                    d.icon = icon;
                    if cur.is_empty() || cur.eq_ignore_ascii_case(prev_default) || cur.eq_ignore_ascii_case("My space") {
                        d.name = space_icon_name(icon).into();
                        self.st.drafts.insert(Field::SpaceName, TextBox::new(&d.name));
                    }
                }
                self.dirty |= topic::VIEW | topic::EDIT;
            }
            Act::SpaceDraftLayout(layout) => {
                if let Some(d) = &mut self.st.space_draft {
                    d.layout = layout;
                }
                self.dirty |= topic::VIEW;
            }
            Act::SpaceDraftSwap(i) => {
                if let Some(d) = &mut self.st.space_draft {
                    let n = d.apps.len();
                    if n > 1 && i < n {
                        d.apps.swap(i, (i + 1) % n);
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Act::SpaceDraftToggleApp(target) => {
                let target = target.trim().to_string();
                if target.is_empty() {
                    return;
                }
                let name = if target.starts_with("http://") || target.starts_with("https://") {
                    target.trim_start_matches("https://").trim_start_matches("http://").split('/').next().unwrap_or(&target).to_string()
                } else {
                    self.st.app_name(&target)
                };
                if let Some(d) = &mut self.st.space_draft {
                    if let Some(pos) = d.apps.iter().position(|a| a.target.eq_ignore_ascii_case(&target)) {
                        d.apps.remove(pos);
                    } else {
                        d.apps.push(SpaceApp { target, name, bounds: None });
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Act::SpaceDraftRemoveApp(i) => {
                if let Some(d) = &mut self.st.space_draft {
                    if i < d.apps.len() {
                        d.apps.remove(i);
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Act::SpaceDraftDnd => {
                if let Some(d) = &mut self.st.space_draft {
                    d.dnd ^= true;
                }
                self.dirty |= topic::VIEW;
            }
            Act::SpaceDraftAllAtOnce => {
                if let Some(d) = &mut self.st.space_draft {
                    d.all_at_once ^= true;
                }
                self.dirty |= topic::VIEW;
            }
            Act::SpaceDraftKeepOpen => {
                if let Some(d) = &mut self.st.space_draft {
                    d.keep_open ^= true;
                }
                self.dirty |= topic::VIEW;
            }
            Act::SpaceDraftMoveApp(idx, delta) => {
                if let Some(d) = &mut self.st.space_draft {
                    let n = d.apps.len();
                    if idx < n && n > 1 {
                        let to = (idx as isize + delta).clamp(0, (n - 1) as isize) as usize;
                        if to != idx {
                            lumo_core::layout::move_item(&mut d.apps, idx, to);
                        }
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Act::SpaceDraftSave => {
                if let Some(mut d) = self.st.space_draft.take() {
                    let typed = self.st.draft(Field::SpaceName).trim().to_string();
                    d.name = if !typed.is_empty() {
                        typed
                    } else if !d.name.trim().is_empty() {
                        d.name.trim().to_string()
                    } else {
                        space_icon_name(d.icon).into()
                    };
                    if d.id.is_empty() {
                        d.id = format!("space-{}", util::now());
                    }
                    self.set(|c| {
                        if let Some(existing) = c.spaces.items.iter_mut().find(|s| s.id == d.id) {
                            *existing = d;
                        } else {
                            c.spaces.items.push(d);
                        }
                    });
                }
                self.st.space_draft_is_new = false;
                self.open(What::Spaces, Some(at.monitor), None);
            }
            Act::SpaceDraftDelete => {
                if let Some(d) = self.st.space_draft.take() {
                    if self.st.active_space.as_deref() == Some(d.id.as_str()) {
                        self.end_space();
                    }
                    self.set(|c| c.spaces.items.retain(|s| s.id != d.id));
                }
                self.st.space_draft_is_new = false;
                self.open(What::Spaces, Some(at.monitor), None);
            }
            Act::SpaceSelect(idx) => {
                if idx < self.st.cfg.spaces.items.len() {
                    self.st.selected_space = if self.st.selected_space == Some(idx) { None } else { Some(idx) };
                    self.dirty |= topic::VIEW;
                }
            }
            Act::SpaceDeleteIdx(idx) => {
                if let Some(sp) = self.st.cfg.spaces.items.get(idx).cloned() {
                    if self.st.active_space.as_deref() == Some(sp.id.as_str()) {
                        self.end_space();
                    }
                    self.st.selected_space = None;
                    self.set(|c| {
                        if idx < c.spaces.items.len() {
                            c.spaces.items.remove(idx);
                        }
                    });
                    self.dirty |= topic::VIEW;
                }
            }
            Act::SpaceDelete(id) => {
                if self.st.active_space.as_deref() == Some(id.as_str()) {
                    self.end_space();
                }
                self.st.selected_space = None;
                self.set(|c| c.spaces.items.retain(|s| s.id != id));
                self.dirty |= topic::VIEW;
            }
            Act::HabitToggle(id) => {
                let today = self.st.today();
                if let Some(h) = self.st.habits.iter_mut().find(|h| h.id == id) {
                    h.toggle(today);
                }
                self.habits_changed();
            }
            Act::HabitDelete(id) => {
                self.st.habits.retain(|h| h.id != id);
                self.habits_changed();
            }
            Act::HabitAdd(name) => {
                let name = name.trim().to_string();
                if !name.is_empty() {
                    let next_id = self.st.habits.iter().map(|h| h.id).max().unwrap_or(0) + 1;
                    self.st.habits.push(Habit { id: next_id, name, days: vec![] });
                    self.habits_changed();
                }
            }
            Act::TrayNativeMenu(i) => {
                if let (Some(t), Some(screen)) = (self.st.tray.get(i).cloned(), self.screen(at.monitor)) {
                    let point = |x: f32, y: f32| (screen.m.x + (x * screen.scale).round() as i32, screen.m.y + (y * screen.scale).round() as i32);
                    let (x, y) = point(at.x, at.y);
                    let ((left, top), (right, bottom)) = (point(at.from.x, at.from.y), point(at.from.right(), at.from.bottom()));
                    self.begin_tray_menu(screen.input, t.hwnd, tray::owner_pid(&t));
                    tray::open_native_menu(&t, x, y, RECT { left, top, right, bottom });
                }
            }
            Act::TrayToggleHide(key) => {
                self.set(|c| {
                    c.bar.toggle_hidden_tray(&key);
                });
            }
            Act::TrayShowAllHidden => {
                self.set(|c| c.bar.hidden_tray.clear());
            }
            Act::TrayOpenLocation(i) => {
                let pid = self
                    .st
                    .background
                    .iter()
                    .find(|b| b.tray_index == i)
                    .map(|b| b.pid)
                    .filter(|&p| p != 0)
                    .or_else(|| self.st.tray.get(i).map(tray::owner_pid))
                    .unwrap_or(0);
                if pid != 0 {
                    self.expect();
                    self.close(false);
                    util::thread("tray-open-location", move || {
                        let _ = tray::open_tray_app_location(pid);
                    });
                }
            }
            Act::DesktopRefresh => {
                util::thread("desktop-refresh", || {
                    let _ = desktop::refresh();
                });
            }
            Act::DesktopNewFolder => {
                let name = tr("New folder").to_string();
                util::thread("desktop-folder", move || {
                    let _ = desktop::create_new_folder(&name);
                });
            }
            Act::DesktopOpenTerminal => {
                self.expect();
                self.close(false);
                util::thread("desktop-term", || {
                    let _ = desktop::open_terminal();
                });
            }
            Act::DesktopToggleIcons => {
                util::thread("desktop-icons", || {
                    let _ = desktop::toggle_icons();
                });
            }
            Act::TrayQuit(i) => {
                if let Some(icon) = self.st.tray.get(i).cloned() {
                    util::thread("tray-quit", move || {
                        let _ = tray::quit(&icon);
                    });
                }
            }
            Act::TrayForceQuit(i) => {
                if let Some(icon) = self.st.tray.get(i).cloned() {
                    util::thread("tray-kill", move || {
                        let _ = tray::force_quit(&icon);
                    });
                }
            }
            Act::CloseExe(exe) => {
                util::thread("close-exe", move || {
                    let _ = lumo_platform::stats::close_exe(&exe);
                });
                self.after(Tick::Stats, 350);
            }
            Act::TileWindows => {
                self.close(false);
                self.tile_windows(at.monitor);
            }
            Act::MailConnect => self.mail_connect(),
            Act::MailRefresh => self.sync_mail(true),
            Act::MailFilter(unread_only) => {
                self.st.mail.unread_only = unread_only;
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailOpen(uid) => self.mail_open(uid),
            Act::MailOpenAccount(_acct, uid) => {
                self.st.mail.setup = false;
                self.open(What::Mail, Some(at.monitor), None);
                self.mail_open(uid);
            }
            Act::MailOpenSetup => {
                let url = self
                    .st
                    .mail
                    .detected
                    .map(|p| p.setup_url)
                    .or_else(|| self.st.mail.provider.map(|p| p.setup_url()))
                    .unwrap_or("");
                if !url.is_empty() {
                    let url = url.to_string();
                    util::thread("mail-setup-url", move || {
                        util::open(&url);
                    });
                }
            }
            Act::MailLoadImage(uid, url) => {
                if !self.st.mail.images.contains_key(&url) && self.st.mail.loading_images.insert(url.clone()) {
                    lumo_platform::mail::fetch_mail_image_async(uid, url, self.link.post(crate::jobs::Msg::Mail));
                }
            }
            Act::MailMarkUnread(uid, unread) => self.mail_mark_unread(uid, unread),
            Act::MailBack => {
                self.st.mail.clear_reader();
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailSetup(on) => {
                self.st.mail.setup = on;
                self.st.mail.error = None;
                if on {
                    self.set_field(Some(Field::MailEmail));
                    let link = self.link.clone();
                    util::thread("proton-bridge-probe", move || {
                        link.send(crate::jobs::Msg::ProtonBridge(lumo_platform::mail::detect_proton_bridge()));
                    });
                } else {
                    self.st.drafts.remove(&Field::MailPassword);
                    self.set_field(None);
                }
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailProvider(p) => {
                self.st.mail.provider = Some(p);
                self.st.mail.detected = Some(lumo_platform::mail::ProviderPreset {
                    provider: p,
                    host: p.default_host(),
                    port: p.default_port(),
                    setup_url: p.setup_url(),
                    setup_label: p.setup_label(),
                    hint: p.hint(),
                });
                self.st.mail.custom_imap = p == lumo_platform::mail::Provider::Custom;
                if !p.default_host().is_empty() {
                    self.st.drafts.insert(Field::MailHost, TextBox::new(p.default_host()));
                }
                self.st.drafts.insert(Field::MailPort, TextBox::new(&p.default_port().to_string()));
                if p == lumo_platform::mail::Provider::Proton {
                    let link = self.link.clone();
                    util::thread("proton-bridge-probe", move || {
                        link.send(crate::jobs::Msg::ProtonBridge(lumo_platform::mail::detect_proton_bridge()));
                    });
                }
                self.dirty |= topic::MAIL | topic::EDIT | topic::VIEW;
            }
            Act::MailToggleCustom => {
                self.st.mail.custom_imap ^= true;
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailRemove(email) => {
                lumo_platform::mail::delete_password(&email);
                let target = email.to_ascii_lowercase();
                self.st.mail.messages.retain(|m| !m.account.eq_ignore_ascii_case(&target));
                for list in self.st.mail.messages_by_folder.values_mut() {
                    list.retain(|m| !m.account.eq_ignore_ascii_case(&target));
                }
                self.set(|c| {
                    c.feeds.mail.retain(|a| !a.email.eq_ignore_ascii_case(&target));
                    c.mail.accounts.retain(|a| !a.email.eq_ignore_ascii_case(&target) && !a.id.eq_ignore_ascii_case(&target));
                });
                if self.st.mail.active_account.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&target)) {
                    self.st.mail.active_account = None;
                }
                if self.st.mail_accounts().is_empty() {
                    self.st.mail.messages_by_folder.clear();
                    self.st.mail.folder_synced.clear();
                    self.st.mail.setup = true;
                }
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailSelectAccount(acct) => {
                self.st.mail.active_account = acct;
                self.st.mail.clear_reader();
                self.st.mail.clear_selection();
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailAddAccount => {
                self.st.mail.setup = true;
                self.st.mail.error = None;
                self.st.drafts.insert(Field::MailEmail, TextBox::default());
                self.st.drafts.insert(Field::MailPassword, TextBox::default());
                self.open(What::Mail, Some(at.monitor), None);
                self.set_field(Some(Field::MailEmail));
                self.dirty |= topic::MAIL | topic::EDIT | topic::VIEW;
            }
            Act::MailRemoveAccount(id_or_email) => {
                let email = self
                    .st
                    .cfg
                    .mail
                    .accounts
                    .iter()
                    .find(|a| a.id == id_or_email || a.email.eq_ignore_ascii_case(&id_or_email))
                    .map(|a| a.email.clone())
                    .unwrap_or(id_or_email);
                self.act(Act::MailRemove(email), at);
            }
            Act::OpenAi => {
                let target = What::Ai;
                if self.is_open(&target, at.monitor) {
                    self.close(true);
                } else {
                    self.open(target, Some(at.monitor), None);
                }
            }
            Act::OpenAccounts(tab) => {
                self.st.accounts_tab = tab;
                self.open(What::Accounts, Some(at.monitor), None);
                self.dirty |= topic::VIEW;
            }
            Act::AiConnectStart(provider) => {
                let auth = provider.default_auth();
                self.st.ai_connect = Some(AiConnectDraft { provider, auth, error: None });
                self.st.drafts.insert(Field::AiLabel, TextBox::new(provider.display_name()));
                self.st.drafts.insert(Field::AiHandle, TextBox::default());
                self.st.drafts.insert(Field::AiSecret, TextBox::default());
                self.st.drafts.insert(Field::AiEndpoint, TextBox::default());
                self.set_field(Some(Field::AiLabel));
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Act::AiConnectCancel => {
                self.st.ai_connect = None;
                self.st.drafts.remove(&Field::AiSecret);
                self.set_field(None);
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Act::AiConnectAuth(auth) => {
                if let Some(d) = &mut self.st.ai_connect {
                    d.auth = auth;
                    d.error = None;
                }
                self.dirty |= topic::VIEW;
            }
            Act::AiConnectSubmit => {
                let Some(draft) = self.st.ai_connect.clone() else { return };
                let label = self.st.draft(Field::AiLabel).trim().to_string();
                let handle = self.st.draft(Field::AiHandle).trim().to_string();
                let secret = self.st.draft(Field::AiSecret).trim().to_string();
                let endpoint = self.st.draft(Field::AiEndpoint).trim().to_string();
                if matches!(draft.auth, lumo_core::config::AiAuthKind::ApiKey | lumo_core::config::AiAuthKind::OAuthToken) && secret.is_empty() {
                    if let Some(d) = &mut self.st.ai_connect {
                        d.error = Some(tr("Enter your API key or token").into());
                    }
                    self.dirty |= topic::VIEW;
                    return;
                }
                if draft.auth == lumo_core::config::AiAuthKind::CustomUrl && endpoint.is_empty() {
                    if let Some(d) = &mut self.st.ai_connect {
                        d.error = Some(tr("Enter a file path or https URL").into());
                    }
                    self.dirty |= topic::VIEW;
                    return;
                }
                let final_label = if label.is_empty() { draft.provider.display_name().to_string() } else { label };
                let slug = if !handle.is_empty() {
                    handle.to_ascii_lowercase()
                } else {
                    format!("{}-{}", final_label.to_ascii_lowercase().replace(' ', "-"), util::now())
                };
                let id = format!("ai:{:?}:{slug}", draft.provider).to_ascii_lowercase();
                if !secret.is_empty() {
                    if let Err(e) = lumo_platform::ai_accounts::save_token(&id, &final_label, &secret) {
                        if let Some(d) = &mut self.st.ai_connect {
                            d.error = Some(e);
                        }
                        self.dirty |= topic::VIEW;
                        return;
                    }
                }
                let acct = lumo_core::config::AiAccount {
                    id,
                    provider: draft.provider,
                    label: final_label.clone(),
                    handle,
                    auth: draft.auth,
                    endpoint,
                    enabled: true,
                };
                self.set(|c| {
                    c.ai.show_island = true;
                    c.ai.connections.retain(|a| a.id != acct.id);
                    c.ai.connections.push(acct);
                });
                self.st.ai_connect = None;
                self.st.drafts.remove(&Field::AiSecret);
                self.set_field(None);
                let conns = self.st.cfg.ai.effective_connections();
                crate::jobs::poll_ai_accounts(&self.link, conns, true);
                self.say(&final_label, tr("Connected"));
                self.dirty |= topic::LIMITS | topic::VIEW;
            }
            Act::AiConnectCopilotDevice => {
                let label_in = self.st.draft(Field::AiLabel).trim().to_string();
                let label = if label_in.is_empty() { "GitHub Copilot".to_string() } else { label_in };
                let id = format!("ai:copilot:{}", util::now());
                crate::jobs::copilot_device_start(&self.link, id, label);
                self.dirty |= topic::VIEW;
            }
            Act::AiCancelDeviceFlow => {
                self.cancel(Tick::CopilotDevicePoll);
                self.st.ai_device_flow = None;
                self.dirty |= topic::VIEW;
            }
            Act::AiToggleAccount(id) => {
                self.set(|c| {
                    if c.ai.connections.is_empty() {
                        c.ai.connections = c.ai.effective_connections();
                    }
                    if let Some(a) = c.ai.connections.iter_mut().find(|a| a.id == id) {
                        a.enabled ^= true;
                    }
                });
                let conns = self.st.cfg.ai.effective_connections();
                crate::jobs::poll_ai_accounts(&self.link, conns, false);
                self.dirty |= topic::LIMITS | topic::VIEW;
            }
            Act::AiRemoveAccount(id) => {
                lumo_platform::ai_accounts::delete_token(&id);
                self.set(|c| {
                    c.ai.connections.retain(|a| a.id != id);
                    c.ai.accounts.remove(&id);
                });
                self.st.ai_accounts_status.retain(|s| s.account_id != id);
                self.st.accounts.retain(|p| p.id != id);
                self.dirty |= topic::LIMITS | topic::VIEW;
            }
            Act::AiRefreshNow => {
                crate::jobs::ai_status(&self.link);
                let conns = self.st.cfg.ai.effective_connections();
                if !conns.is_empty() {
                    crate::jobs::poll_ai_accounts(&self.link, conns, true);
                }
                self.dirty |= topic::LIMITS | topic::VIEW;
            }
            Act::ToggleAiIsland => {
                self.set(|c| c.ai.show_island ^= true);
                self.dirty |= topic::LIMITS | topic::VIEW;
            }
            Act::OpenVault => {
                let target = What::Vault;
                if self.is_open(&target, at.monitor) {
                    self.close(true);
                } else {
                    self.open(target, Some(at.monitor), None);
                }
            }
            Act::VaultSelectAccount(acct) => {
                self.st.vault.active_account = acct;
                self.st.vault.last_activity = Instant::now();
                self.dirty |= topic::VIEW;
            }
            Act::VaultAddStart(provider) => {
                let auth = match provider {
                    lumo_core::config::VaultProvider::Bitwarden => lumo_core::config::VaultAuthKind::BitwardenPassword,
                    lumo_core::config::VaultProvider::ProtonPass => {
                        if self.st.vault.proton_cli_available {
                            lumo_core::config::VaultAuthKind::ProtonPassCli
                        } else {
                            lumo_core::config::VaultAuthKind::ProtonEncryptedImport
                        }
                    }
                };
                self.st.vault.adding = Some(provider);
                self.st.vault.add_auth = auth;
                self.st.vault.unlock_target = None;
                self.st.vault.error = None;
                self.st.drafts.insert(Field::VaultLabel, TextBox::new(provider.display_name()));
                self.st.drafts.insert(Field::VaultEmail, TextBox::default());
                self.st.drafts.insert(Field::VaultPassword, TextBox::default());
                self.st.drafts.insert(Field::VaultServer, TextBox::new("https://vault.bitwarden.com"));
                self.st.drafts.insert(Field::Vault2FA, TextBox::default());
                self.st.drafts.insert(Field::VaultApiClient, TextBox::default());
                self.st.drafts.insert(Field::VaultApiSecret, TextBox::default());
                self.set_field(Some(Field::VaultEmail));
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Act::VaultAddCancel => {
                self.st.vault.adding = None;
                self.st.vault.unlock_target = None;
                self.st.vault.two_factor_account = None;
                self.st.vault.error = None;
                self.st.drafts.remove(&Field::VaultPassword);
                self.st.drafts.remove(&Field::Vault2FA);
                self.st.drafts.remove(&Field::VaultApiSecret);
                self.set_field(None);
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Act::VaultAddAuth(auth) => {
                self.st.vault.add_auth = auth;
                self.st.vault.error = None;
                self.dirty |= topic::VIEW;
            }
            Act::VaultUnlockBitwarden(account_id) => {
                let Some(acct) = self.st.cfg.vault.accounts.iter().find(|a| a.id == account_id).cloned() else { return };
                let pw = self.st.draft(Field::VaultPassword).to_string();
                if pw.is_empty() {
                    self.st.vault.unlock_target = Some(account_id);
                    self.st.vault.adding = None;
                    self.st.vault.error = None;
                    self.st.drafts.insert(Field::VaultPassword, TextBox::default());
                    self.set_field(Some(Field::VaultPassword));
                    self.dirty |= topic::EDIT | topic::VIEW;
                    return;
                }
                let server = if acct.server_url.trim().is_empty() { "https://vault.bitwarden.com".to_string() } else { acct.server_url };
                let auth = lumo_platform::vault::BitwardenAuth::Password {
                    email: acct.email,
                    password: pw,
                    two_factor: None,
                };
                self.st.vault.syncing = true;
                self.st.vault.error = None;
                crate::jobs::vault_bitwarden_sync(&self.link, account_id, server, auth);
                self.dirty |= topic::VIEW;
            }
            Act::VaultConnectBitwarden => {
                let email = self.st.draft(Field::VaultEmail).trim().to_string();
                let pw = self.st.draft(Field::VaultPassword).to_string();
                let server_in = self.st.draft(Field::VaultServer).trim().to_string();
                let server = if server_in.is_empty() { "https://vault.bitwarden.com".into() } else { server_in };
                let label_in = self.st.draft(Field::VaultLabel).trim().to_string();
                let label = if label_in.is_empty() { email.clone() } else { label_in };
                if email.is_empty() || pw.is_empty() {
                    self.st.vault.error = Some(tr("Enter email and master password").into());
                    self.dirty |= topic::VIEW;
                    return;
                }
                let id = format!("vault:bw:{}", email.to_ascii_lowercase());
                let auth_kind = self.st.vault.add_auth;
                let auth = if auth_kind == lumo_core::config::VaultAuthKind::BitwardenApiKey {
                    let client_id = self.st.draft(Field::VaultApiClient).trim().to_string();
                    let client_secret = self.st.draft(Field::VaultApiSecret).trim().to_string();
                    if client_id.is_empty() || client_secret.is_empty() {
                        self.st.vault.error = Some(tr("Enter API client ID and secret").into());
                        self.dirty |= topic::VIEW;
                        return;
                    }
                    lumo_platform::vault::BitwardenAuth::ApiKey {
                        client_id,
                        client_secret,
                        email: email.clone(),
                        master_password: pw,
                    }
                } else {
                    lumo_platform::vault::BitwardenAuth::Password {
                        email: email.clone(),
                        password: pw,
                        two_factor: None,
                    }
                };
                let acct = lumo_core::config::VaultAccount {
                    id: id.clone(),
                    provider: lumo_core::config::VaultProvider::Bitwarden,
                    label,
                    email,
                    server_url: server.clone(),
                    auth: auth_kind,
                    enabled: true,
                };
                self.set(|c| {
                    c.vault.accounts.retain(|a| a.id != acct.id);
                    c.vault.accounts.push(acct);
                });
                self.st.vault.syncing = true;
                self.st.vault.error = None;
                crate::jobs::vault_bitwarden_sync(&self.link, id, server, auth);
                self.dirty |= topic::VIEW;
            }
            Act::VaultSubmit2FA(account_id) => {
                let code = self.st.draft(Field::Vault2FA).trim().to_string();
                let pw = self.st.draft(Field::VaultPassword).to_string();
                let Some(acct) = self.st.cfg.vault.accounts.iter().find(|a| a.id == account_id).cloned() else { return };
                if code.is_empty() || pw.is_empty() {
                    self.st.vault.error = Some(tr("Enter your two-factor code").into());
                    self.dirty |= topic::VIEW;
                    return;
                }
                let provider = self
                    .st
                    .vault
                    .two_factor_account
                    .as_ref()
                    .and_then(|(_, list)| list.first().copied())
                    .unwrap_or(0);
                let server = if acct.server_url.trim().is_empty() { "https://vault.bitwarden.com".into() } else { acct.server_url };
                let auth = lumo_platform::vault::BitwardenAuth::Password {
                    email: acct.email,
                    password: pw,
                    two_factor: Some((provider, code)),
                };
                self.st.vault.syncing = true;
                self.st.vault.error = None;
                crate::jobs::vault_bitwarden_sync(&self.link, account_id, server, auth);
                self.dirty |= topic::VIEW;
            }
            Act::VaultConnectProtonCli => {
                let email = self.st.draft(Field::VaultEmail).trim().to_string();
                let label_in = self.st.draft(Field::VaultLabel).trim().to_string();
                let label = if label_in.is_empty() {
                    if email.is_empty() { "Proton Pass".into() } else { email.clone() }
                } else {
                    label_in
                };
                let id = if email.is_empty() {
                    "vault:proton:cli".into()
                } else {
                    format!("vault:proton:{}", email.to_ascii_lowercase())
                };
                let acct = lumo_core::config::VaultAccount {
                    id: id.clone(),
                    provider: lumo_core::config::VaultProvider::ProtonPass,
                    label,
                    email: email.clone(),
                    server_url: String::new(),
                    auth: lumo_core::config::VaultAuthKind::ProtonPassCli,
                    enabled: true,
                };
                self.set(|c| {
                    c.vault.accounts.retain(|a| a.id != acct.id);
                    c.vault.accounts.push(acct);
                });
                self.st.vault.syncing = true;
                self.st.vault.error = None;
                crate::jobs::vault_proton_sync(&self.link, id, email, true);
                self.dirty |= topic::VIEW;
            }
            Act::VaultLaunchProtonLogin => {
                util::thread("proton-login", || {
                    let _ = lumo_platform::vault::launch_proton_pass_login();
                });
                self.say("Proton Pass", tr("Complete sign-in in the terminal"));
            }
            Act::VaultImportProtonJson => {
                let email = self.st.draft(Field::VaultEmail).trim().to_string();
                let label_in = self.st.draft(Field::VaultLabel).trim().to_string();
                let label = if label_in.is_empty() { "Proton Pass".into() } else { label_in };
                let id = if email.is_empty() {
                    format!("vault:proton:import:{}", util::now())
                } else {
                    format!("vault:proton:{}", email.to_ascii_lowercase())
                };
                self.st.vault.syncing = true;
                self.st.vault.error = None;
                crate::jobs::vault_import_proton_json(&self.link, id, label);
                self.dirty |= topic::VIEW;
            }
            Act::VaultSyncAll => {
                self.st.vault.last_activity = Instant::now();
                let accts = self.st.cfg.vault.accounts.clone();
                let mut started = false;
                for a in accts.into_iter().filter(|a| a.enabled) {
                    if a.provider == lumo_core::config::VaultProvider::ProtonPass {
                        let use_cli = a.auth == lumo_core::config::VaultAuthKind::ProtonPassCli;
                        crate::jobs::vault_proton_sync(&self.link, a.id, a.email, use_cli);
                        started = true;
                    }
                }
                if started {
                    self.st.vault.syncing = true;
                }
                self.dirty |= topic::VIEW;
            }
            Act::VaultLock => self.lock_vault(),
            Act::VaultRemoveAccount(id) => {
                lumo_platform::vault::delete_secret(&id);
                lumo_platform::vault::delete_dpapi_vault(&id);
                self.st.vault.items.retain(|it| it.account_id != id);
                if self.st.vault.active_account.as_deref() == Some(id.as_str()) {
                    self.st.vault.active_account = None;
                }
                self.set(|c| c.vault.accounts.retain(|a| a.id != id));
                if self.st.cfg.vault.accounts.is_empty() {
                    self.lock_vault();
                }
                self.dirty |= topic::VIEW;
            }
            Act::VaultCopyUser(item_id) => {
                self.st.vault.last_activity = Instant::now();
                if let Some(it) = self.st.vault.items.iter().find(|it| it.id == item_id).cloned() {
                    if !it.username.is_empty() && self.copy(&it.username) {
                        self.st.vault.copied_hint = Some((tr("Username copied").into(), Instant::now() + Duration::from_secs(2)));
                        self.dirty |= topic::VIEW;
                    }
                }
            }
            Act::VaultCopyPassword(item_id) => {
                self.st.vault.last_activity = Instant::now();
                if let Some(it) = self.st.vault.items.iter().find(|it| it.id == item_id).cloned() {
                    if !it.password.is_empty() {
                        let secs = self.st.cfg.vault.clear_clipboard_secs;
                        if self.run.hands_off || lumo_platform::vault::copy_secret_to_clipboard(&it.password, secs) {
                            self.st.vault.copied_hint = Some((
                                tr("Password copied · clears in {}s").replace("{}", &secs.to_string()),
                                Instant::now() + Duration::from_secs(2),
                            ));
                            self.dirty |= topic::VIEW;
                        }
                    }
                }
            }
            Act::VaultCopyTotp(item_id) => {
                self.st.vault.last_activity = Instant::now();
                if let Some(it) = self.st.vault.items.iter().find(|it| it.id == item_id).cloned() {
                    if let Some(sec) = &it.totp_secret {
                        if let Some(totp) = lumo_platform::vault::compute_totp(sec, lumo_platform::vault::now_unix_secs()) {
                            let secs = self.st.cfg.vault.clear_clipboard_secs;
                            if self.run.hands_off || lumo_platform::vault::copy_secret_to_clipboard(&totp.code, secs) {
                                self.st.vault.copied_hint = Some((tr("Code copied").into(), Instant::now() + Duration::from_secs(2)));
                                self.dirty |= topic::VIEW;
                            }
                        }
                    }
                }
            }
            Act::VaultToggleReveal(item_id) => {
                self.st.vault.last_activity = Instant::now();
                if self.st.vault.revealed_id.as_deref() == Some(item_id.as_str()) {
                    self.st.vault.revealed_id = None;
                } else {
                    self.st.vault.revealed_id = Some(item_id);
                }
                self.dirty |= topic::VIEW;
            }
            Act::VaultOpenUri(uri) => {
                self.st.vault.last_activity = Instant::now();
                if !uri.trim().is_empty() {
                    self.act(Act::Url(uri), at);
                }
            }
            Act::MailFolder(folder) => self.mail_switch_folder(folder),
            Act::MailDelete(uid) => self.mail_delete(vec![uid]),
            Act::MailDeleteSelected => {
                let uids: Vec<u32> = self.st.mail.selected.iter().copied().collect();
                self.st.mail.clear_selection();
                self.mail_delete(uids);
            }
            Act::MailStar(uid) => self.mail_star(uid),
            Act::MailMarkAllRead => self.mail_mark_all_read(),
            Act::MailToggleSelectMode => {
                self.st.mail.selecting ^= true;
                if !self.st.mail.selecting {
                    self.st.mail.selected.clear();
                }
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailToggleSelect(uid) => {
                if !self.st.mail.selected.remove(&uid) {
                    self.st.mail.selected.insert(uid);
                    self.st.mail.selecting = true;
                }
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailSelectAll => {
                let visible: Vec<u32> = self.st.mail.visible_messages().iter().map(|m| m.uid).collect();
                let all_selected = !visible.is_empty() && visible.iter().all(|u| self.st.mail.selected.contains(u));
                self.st.mail.selected.clear();
                if !all_selected {
                    self.st.mail.selecting = true;
                    for u in visible {
                        self.st.mail.selected.insert(u);
                    }
                }
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Act::MailMarkSelectedRead => self.mail_mark_selected_read(),
            Act::MailReplyToggle => {
                self.st.mail.reply_open ^= true;
                if self.st.mail.reply_open {
                    self.st.mail.forward_open = false;
                    self.st.mail.reply_status = None;
                    self.st.drafts.entry(Field::MailReply).or_default();
                    self.set_field(Some(Field::MailReply));
                } else if self.st.field == Some(Field::MailReply) {
                    self.set_field(None);
                }
                self.dirty |= topic::MAIL | topic::EDIT | topic::VIEW;
            }
            Act::MailReplySend => {
                let body = self.st.draft(Field::MailReply).trim().to_string();
                let Some(uid) = self.st.mail.open_uid else { return };
                if body.is_empty() || self.st.mail.reply_sending {
                    return;
                }
                let rich = self.st.mail.open_rich.as_ref().filter(|(u, _)| *u == uid).map(|(_, r)| r);
                let msg = self
                    .st
                    .mail
                    .messages
                    .iter()
                    .find(|m| m.uid == uid)
                    .or_else(|| self.st.mail.messages_by_folder.values().flatten().find(|m| m.uid == uid));
                let Some(msg) = msg else { return };
                let to = rich
                    .map(|r| if !r.reply_to.trim().is_empty() { r.reply_to.trim() } else { r.from_addr.trim() })
                    .filter(|s| !s.is_empty())
                    .unwrap_or(msg.from_email.trim())
                    .to_string();
                if to.is_empty() {
                    self.st.mail.reply_status = Some(tr("Missing recipient address").into());
                    self.dirty |= topic::MAIL | topic::VIEW;
                    return;
                }
                let in_reply_to = rich.map(|r| r.message_id.clone()).unwrap_or_default();
                let subject = msg.subject.clone();
                let acct_email = msg.account.clone();
                if let Some(acct) = self
                    .st
                    .mail_accounts()
                    .into_iter()
                    .find(|a| a.email.eq_ignore_ascii_case(&acct_email))
                    .or_else(|| self.st.mail_accounts().into_iter().next())
                {
                    self.st.mail.reply_sending = true;
                    self.st.mail.reply_status = None;
                    lumo_platform::mail::send_reply_async(acct, uid, to, subject, in_reply_to, body, self.link.post(crate::jobs::Msg::Mail));
                    self.dirty |= topic::MAIL | topic::VIEW;
                }
            }
            Act::MailForwardToggle => {
                self.st.mail.forward_open ^= true;
                if self.st.mail.forward_open {
                    self.st.mail.reply_open = false;
                    self.st.mail.forward_status = None;
                    self.st.drafts.entry(Field::MailForwardTo).or_default();
                    self.st.drafts.entry(Field::MailForwardNote).or_default();
                    self.set_field(Some(Field::MailForwardTo));
                } else if matches!(self.st.field, Some(Field::MailForwardTo | Field::MailForwardNote)) {
                    self.set_field(None);
                }
                self.dirty |= topic::MAIL | topic::EDIT | topic::VIEW;
            }
            Act::MailForwardSend => {
                let to = self.st.draft(Field::MailForwardTo).trim().to_string();
                let note = self.st.draft(Field::MailForwardNote).trim().to_string();
                let Some(uid) = self.st.mail.open_uid else { return };
                if self.st.mail.forward_sending {
                    return;
                }
                if to.is_empty() || !to.contains('@') {
                    self.st.mail.forward_status = Some(tr("Enter a valid email address").into());
                    self.dirty |= topic::MAIL | topic::VIEW;
                    return;
                }
                let rich = self.st.mail.open_rich.as_ref().filter(|(u, _)| *u == uid).map(|(_, r)| r);
                let open_body = self.st.mail.open_body.as_ref().filter(|(u, _)| *u == uid).map(|(_, b)| b.as_str());
                let msg = self
                    .st
                    .mail
                    .messages
                    .iter()
                    .find(|m| m.uid == uid)
                    .or_else(|| self.st.mail.messages_by_folder.values().flatten().find(|m| m.uid == uid));
                let Some(msg) = msg else { return };
                let original_from = if !msg.from_name.trim().is_empty() && !msg.from_email.trim().is_empty() {
                    format!("{} <{}>", msg.from_name.trim(), msg.from_email.trim())
                } else if !msg.from_email.trim().is_empty() {
                    msg.from_email.clone()
                } else {
                    msg.from_name.clone()
                };
                let original_body = rich
                    .map(|r| r.text.as_str())
                    .or(open_body)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(msg.snippet.as_str())
                    .to_string();
                let subject = msg.subject.clone();
                let original_date = msg.at;
                let acct_email = msg.account.clone();
                if let Some(acct) = self
                    .st
                    .mail_accounts()
                    .into_iter()
                    .find(|a| a.email.eq_ignore_ascii_case(&acct_email))
                    .or_else(|| self.st.mail_accounts().into_iter().next())
                {
                    self.st.mail.forward_sending = true;
                    self.st.mail.forward_status = None;
                    lumo_platform::mail::send_forward_async(
                        acct,
                        uid,
                        to,
                        subject,
                        original_from,
                        original_date,
                        original_body,
                        note,
                        self.link.post(crate::jobs::Msg::Mail),
                    );
                    self.dirty |= topic::MAIL | topic::VIEW;
                }
            }
            Act::MailUnsubscribe(uid) => {
                if self.st.mail.unsubscribing {
                    return;
                }
                let rich = self.st.mail.open_rich.as_ref().filter(|(u, _)| *u == uid).map(|(_, r)| r).cloned();
                let Some(rich) = rich else { return };
                if rich.list_unsubscribe_url.is_none() && rich.list_unsubscribe_mailto.is_none() {
                    return;
                }
                let acct_email = self
                    .st
                    .mail
                    .messages
                    .iter()
                    .find(|m| m.uid == uid)
                    .or_else(|| self.st.mail.messages_by_folder.values().flatten().find(|m| m.uid == uid))
                    .map(|m| m.account.clone())
                    .unwrap_or_default();
                if let Some(acct) = self
                    .st
                    .mail_accounts()
                    .into_iter()
                    .find(|a| a.email.eq_ignore_ascii_case(&acct_email))
                    .or_else(|| self.st.mail_accounts().into_iter().next())
                {
                    self.st.mail.unsubscribing = true;
                    self.st.mail.unsub_status = None;
                    lumo_platform::mail::unsubscribe_async(
                        acct,
                        uid,
                        rich.list_unsubscribe_url,
                        rich.list_unsubscribe_mailto,
                        rich.list_unsubscribe_post,
                        self.link.post(crate::jobs::Msg::Mail),
                    );
                    self.dirty |= topic::MAIL | topic::VIEW;
                }
            }
            Act::MuteNotify(aumid) => {
                if !aumid.is_empty() {
                    self.set(|c| {
                        if !c.alerts.muted.contains(&aumid) {
                            c.alerts.muted.push(aumid);
                        }
                    });
                }
                if let Some(t) = self.st.toast.take() {
                    if t.note.id != 0 {
                        self.dismiss(t.note.id);
                    }
                }
                self.dirty |= topic::NOTES;
            }
            Act::Paste(id) => self.paste(id),
            Act::StashCopy(id) => self.copy_item(id),
            Act::Sort(s) => self.sort_clips(s),
            Act::Edit(p) => {
                if let Ok(pixels) = os::image::load(&p, 4096) {
                    self.drop_shot();
                    self.open_shot_editor(pixels, Some(std::path::PathBuf::from(p)));
                } else {
                    self.draw_on(p);
                }
            }
            Act::StashPin(id) | Act::ClipTogglePin(id) => {
                self.st.stash.toggle_pin(id);
                self.forget_pictures(vec![]);
                self.save();
            }
            Act::StashDelete(id) => self.delete_clips(&[id]),
            Act::StashClear => self.clear_clips(),
            Act::ClipsToggleSelectMode => {
                self.st.clips_selecting ^= true;
                if !self.st.clips_selecting {
                    self.st.clips_selected.clear();
                }
                self.dirty |= topic::LISTS | topic::VIEW;
            }
            Act::ClipsToggleSelect(id) => {
                if !self.st.clips_selected.remove(&id) {
                    self.st.clips_selected.insert(id);
                    self.st.clips_selecting = true;
                }
                self.dirty |= topic::LISTS | topic::VIEW;
            }
            Act::ClipsSelectAll => {
                let visible = self.st.clips.clone();
                let all_selected = !visible.is_empty() && visible.iter().all(|id| self.st.clips_selected.contains(id));
                self.st.clips_selected.clear();
                if !all_selected {
                    self.st.clips_selecting = true;
                    for id in visible {
                        self.st.clips_selected.insert(id);
                    }
                }
                self.dirty |= topic::LISTS | topic::VIEW;
            }
            Act::ClipsDelete(id) => self.delete_clips(&[id]),
            Act::ClipsDeleteSelected => {
                let ids: Vec<u64> = self.st.clips_selected.drain().collect();
                self.st.clips_selecting = false;
                if !ids.is_empty() {
                    self.delete_clips(&ids);
                } else {
                    self.dirty |= topic::LISTS | topic::VIEW;
                }
            }
            Act::OpenShelf => {
                let target = What::Shelf;
                if self.is_open(&target, at.monitor) {
                    self.close(true);
                } else {
                    self.open(target, Some(at.monitor), None);
                }
            }
            Act::OpenDrop => {
                if !self.st.drop.active {
                    self.start_drop();
                }
                if !self.is_open(&What::Shelf, at.monitor) {
                    self.open(What::Shelf, Some(at.monitor), None);
                }
            }
            Act::DropToggle => self.toggle_drop(),
            Act::DropToggleAlwaysReady => {
                self.set(|c| {
                    c.drop.always_ready = !c.drop.always_ready;
                });
                if self.st.cfg.drop.should_auto_start() && self.drop_server.is_none() {
                    self.start_drop_background();
                } else {
                    self.stop_drop_if_idle();
                }
                self.dirty |= topic::VIEW | topic::PILL;
            }
            Act::DropUnpair(id) => {
                self.set(|c| {
                    c.drop.remove_paired(&id);
                });
                self.sync_drop_tokens();
                self.stop_drop_if_idle();
                self.dirty |= topic::VIEW | topic::PILL;
            }
            Act::DropCopyUrl => {
                if !self.st.drop.url.is_empty() {
                    let _ = lumo_platform::clipboard::write(0, &lumo_platform::clipboard::Clip::Text(self.st.drop.url.clone()));
                    self.st.shelf_result = Some((tr("Link copied").into(), Instant::now() + Duration::from_secs(3)));
                    self.dirty |= topic::VIEW;
                }
            }
            Act::DropOpenFolder => {
                let dir = lumo_platform::airdrop::drop_folder();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
            }
            Act::ShelfDragItem(id) => {
                let scale = self.screen(at.monitor).map_or(1.0, |s| s.scale);
                self.take_out_shelf(Some(id), scale);
            }
            Act::ShelfDragAll => {
                let scale = self.screen(at.monitor).map_or(1.0, |s| s.scale);
                self.take_out_shelf(None, scale);
            }
            Act::ShelfCopy(id) => {
                if let Some(item) = self.st.shelf.iter().find(|it| it.id == id).cloned() {
                    let copied = if let Some(p) = &item.path {
                        let s = p.to_string_lossy().to_string();
                        self.copy(&s)
                    } else if let Some(u) = &item.url {
                        self.copy(u)
                    } else {
                        false
                    };
                    if copied {
                        self.say(tr("Copied"), &item.name);
                    }
                }
            }
            Act::ShelfOpen(id) => {
                if let Some(item) = self.st.shelf.iter().find(|it| it.id == id).cloned() {
                    let target = item.path.map(|p| p.to_string_lossy().to_string()).or(item.url);
                    if let Some(t) = target {
                        self.act(Act::Url(t), at);
                    }
                }
            }
            Act::ShelfRemove(id) => {
                if let Some(pos) = self.st.shelf.iter().position(|it| it.id == id) {
                    let removed = self.st.shelf.remove(pos);
                    self.st.release_shelf_icons_if_empty();
                    self.arm_undo(UndoKind::Shelf(vec![removed]), tr("Removed from shelf"));
                    if self.st.shelf.is_empty() {
                        util::trim_memory();
                    }
                    self.dirty |= topic::PILL | topic::LISTS | topic::VIEW;
                }
            }
            Act::ShelfClear => {
                if !self.st.shelf.is_empty() {
                    let removed = std::mem::take(&mut self.st.shelf);
                    let label = if removed.len() == 1 {
                        tr("Removed from shelf").to_string()
                    } else {
                        tr("Shelf cleared").to_string()
                    };
                    self.st.release_shelf_icons_if_empty();
                    self.sync_drop_shelf();
                    self.arm_undo(UndoKind::Shelf(removed), label);
                    util::trim_memory();
                    self.dirty |= topic::PILL | topic::LISTS | topic::VIEW;
                }
            }
            Act::ShelfConvertImage(id, fmt) => {
                if self.st.shelf_busy.is_none() {
                    if let Some(path) = self.st.shelf.iter().find(|it| it.id == id).and_then(|it| it.path.clone()) {
                        self.st.shelf_busy = Some(format!("Converting to {}...", fmt.ext().to_ascii_uppercase()));
                        self.st.shelf_result = None;
                        jobs::shelf_convert(&self.link, path, fmt);
                        self.dirty |= topic::VIEW;
                    }
                }
            }
            Act::ShelfCompressImage(id) => {
                if self.st.shelf_busy.is_none() {
                    if let Some(path) = self.st.shelf.iter().find(|it| it.id == id).and_then(|it| it.path.clone()) {
                        self.st.shelf_busy = Some("Compressing image...".into());
                        self.st.shelf_result = None;
                        jobs::shelf_compress(&self.link, path);
                        self.dirty |= topic::VIEW;
                    }
                }
            }
            Act::ShelfStripExif(id) => {
                if self.st.shelf_busy.is_none() {
                    if let Some(path) = self.st.shelf.iter().find(|it| it.id == id).and_then(|it| it.path.clone()) {
                        self.st.shelf_busy = Some("Stripping EXIF...".into());
                        self.st.shelf_result = None;
                        jobs::shelf_strip_exif(&self.link, path);
                        self.dirty |= topic::VIEW;
                    }
                }
            }
            Act::DropPreviewDismiss => {
                self.cancel(Tick::DropPreviewClose);
                self.st.drop_preview = None;
                if self.panel() == Some(&What::DropPreview) {
                    self.close(false);
                }
                self.dirty |= topic::VIEW | topic::PILL;
            }
            Act::EditorTool(tool) => {
                if self.st.editor.text_at.is_some() && tool != lumo_core::annotate::AnnotationTool::Text {
                    self.commit_editor_text();
                }
                self.st.editor.tool = tool;
                self.st.editor.active = None;
                self.st.editor.crop_drag = None;
                self.dirty |= topic::VIEW;
            }
            Act::EditorColor(col) => {
                self.st.editor.color = col;
                self.dirty |= topic::VIEW;
            }
            Act::EditorThickness(th) => {
                self.st.editor.thickness = th;
                self.dirty |= topic::VIEW;
            }
            Act::EditorUndo => {
                self.st.editor.doc.undo();
                self.dirty |= topic::VIEW;
            }
            Act::EditorRedo => {
                self.st.editor.doc.redo();
                self.dirty |= topic::VIEW;
            }
            Act::EditorClear => {
                self.st.editor.doc.clear();
                self.st.editor.active = None;
                self.st.editor.crop_drag = None;
                self.st.editor.text_at = None;
                if self.st.field == Some(Field::EditorText) {
                    self.set_field(None);
                }
                self.dirty |= topic::VIEW;
            }
            Act::EditorCommitText => {
                self.commit_editor_text();
            }
            Act::EditorCopy => {
                self.commit_editor_text();
                if let Some(src) = self.st.editor.pixels.clone() {
                    let rendered = os::capture::rasterize_annotations(&src, &self.st.editor.doc);
                    self.last_clip_drop_at = Some(Instant::now());
                    match os::image::copy_pixels_to_clipboard(&rendered) {
                        Ok(()) => {
                            self.st.editor.saved_notice = Some((tr("Copied").into(), Instant::now() + Duration::from_secs(2)));
                        }
                        Err(e) => {
                            self.st.editor.saved_notice = Some((format!("{e}"), Instant::now() + Duration::from_secs(3)));
                        }
                    }
                    self.dirty |= topic::VIEW;
                }
            }
            Act::EditorSave => {
                self.commit_editor_text();
                if let Some(src) = self.st.editor.pixels.clone() {
                    let rendered = os::capture::rasterize_annotations(&src, &self.st.editor.doc);
                    match os::capture::save_screenshot(&rendered, self.st.cfg.capture.shot_quality, None) {
                        Ok(path) => {
                            if self.st.cfg.capture.shot_copy_clipboard {
                                self.last_clip_drop_at = Some(Instant::now());
                                let _ = os::image::copy_pixels_to_clipboard(&rendered);
                            }
                            self.st.editor.source_path = Some(path);
                            self.st.editor.saved_notice = Some((tr("Saved").into(), Instant::now() + Duration::from_secs(3)));
                        }
                        Err(e) => {
                            self.st.editor.saved_notice = Some((format!("{e}"), Instant::now() + Duration::from_secs(3)));
                        }
                    }
                    self.dirty |= topic::VIEW;
                }
            }
            Act::EditorToShelf => {
                self.commit_editor_text();
                if let Some(src) = self.st.editor.pixels.clone() {
                    let rendered = os::capture::rasterize_annotations(&src, &self.st.editor.doc);
                    match os::capture::save_screenshot(&rendered, self.st.cfg.capture.shot_quality, None) {
                        Ok(path) => {
                            let path_str = path.to_string_lossy().to_string();
                            self.st.editor.source_path = Some(path.clone());
                            self.st.shelf_add_paths(vec![path], Instant::now());
                            self.st.wanted.borrow_mut().insert(format!("preview:{path_str}"));
                            self.sync_drop_shelf();
                            self.st.editor.saved_notice = Some((format!("{} · {}", tr("Saved"), tr("File Shelf")), Instant::now() + Duration::from_secs(3)));
                        }
                        Err(e) => {
                            self.st.editor.saved_notice = Some((format!("{e}"), Instant::now() + Duration::from_secs(3)));
                        }
                    }
                    self.dirty |= topic::VIEW | topic::PILL | topic::ICONS;
                }
            }
            Act::ShelfZipAll => {
                if self.st.shelf_busy.is_none() {
                    let paths: Vec<std::path::PathBuf> = self.st.shelf.iter().filter_map(|it| it.path.clone()).collect();
                    if !paths.is_empty() {
                        self.st.shelf_busy = Some("Creating ZIP archive...".into());
                        self.st.shelf_result = None;
                        jobs::shelf_zip(&self.link, paths);
                        self.dirty |= topic::VIEW;
                    }
                }
            }
            Act::TransferOpen(id) => {
                let target = self
                    .st
                    .transfers
                    .iter()
                    .find(|t| t.id == id)
                    .or_else(|| self.st.completed_transfer.as_ref().map(|(t, _)| t).filter(|t| t.id == id))
                    .and_then(|t| t.path.clone());
                let open_path = if let Some(p) = target.filter(|p| p.exists()) {
                    p.to_string_lossy().to_string()
                } else {
                    std::env::var("USERPROFILE")
                        .map(|u| format!("{u}\\Downloads"))
                        .unwrap_or_else(|_| "shell:Downloads".into())
                };
                self.st.completed_transfer = None;
                self.dirty |= topic::PILL;
                self.act(Act::Url(open_path), at);
            }
            Act::TransferReveal(id) => {
                let target = self
                    .st
                    .transfers
                    .iter()
                    .find(|t| t.id == id)
                    .or_else(|| self.st.completed_transfer.as_ref().map(|(t, _)| t).filter(|t| t.id == id))
                    .and_then(|t| t.path.clone());
                if let Some(p) = target {
                    self.act(Act::Reveal(p.to_string_lossy().to_string()), at);
                } else if let Ok(u) = std::env::var("USERPROFILE") {
                    self.act(Act::Url(format!("{u}\\Downloads")), at);
                }
                self.st.completed_transfer = None;
                self.dirty |= topic::PILL;
            }
            Act::TransferDismiss => {
                self.st.completed_transfer = None;
                self.st.transfers.clear();
                self.dirty |= topic::PILL;
            }
            Act::CaffeineSet(mins) => {
                self.set_caffeine(mins);
            }
            Act::UsbRefresh => {
                self.st.usb_locked = None;
                jobs::usb_list(&self.link);
                self.dirty |= topic::VIEW;
            }
            Act::UsbEject(letter) => {
                if self.st.usb_ejecting.is_none() {
                    self.st.usb_ejecting = Some(letter);
                    self.st.usb_locked = None;
                    jobs::usb_eject(&self.link, letter);
                    self.dirty |= topic::VIEW;
                }
            }
            Act::BundleExport => {
                let json = lumo_core::bundle::export_bundle(&self.st.cfg);
                jobs::bundle_export(&self.link, json);
            }
            Act::BundleImport => {
                jobs::bundle_import(&self.link, self.st.cfg.clone());
            }
            Act::UndoDelete => self.perform_undo(),
            Act::UndoDismiss => self.dismiss_undo(),
            Act::TodoDone(i) => {
                if let Some(t) = self.st.todos.get_mut(i) {
                    t.done ^= true;
                }
                self.todos_changed();
            }
            Act::TodoDelete(i) => {
                if i < self.st.todos.len() {
                    let removed = self.st.todos.remove(i);
                    self.arm_undo(UndoKind::Todos(vec![removed]), tr("Task deleted"));
                }
                self.todos_changed();
            }
            Act::Agent(id) => {
                if self.st.toast.as_ref().is_some_and(|t| t.to == To::Thread(id.clone())) {
                    self.st.toast = None;
                    self.dirty |= topic::NOTES;
                }
                if let Some(link) = lumo_platform::agents::root().and_then(|r| lumo_platform::agents::link(&r, &id)) {
                    self.act(Act::Url(link), at);
                }
            }
            Act::NoteOpen(id) => {
                // 1. Screenshot toast: open the saved image directly.
                if let Some(shot_id) = self.st.toast.as_ref().filter(|t| t.note.id == id).and_then(|t| t.shot_id) {
                    self.act(Act::OpenShot(shot_id), at);
                    return;
                }
                let mail_target = self.mail_notif_target(id);
                let note = self.st.notes.iter().find(|n| n.id == id).or(self.st.toast.as_ref().map(|t| &t.note)).cloned();
                self.dismiss(id);
                if let Some((acct, uid)) = mail_target {
                    self.act(Act::MailOpenAccount(acct, uid), at);
                    return;
                }
                if let Some(n) = note {
                    // 1b. Lumo Update notification: jump directly into What's New & Update!
                    if id == 0x7FFF_0001 || n.aumid == "lumo:update" {
                        self.open(What::Update, Some(at.monitor), None);
                        return;
                    }
                    // 2. Smooth Mail notification: jump straight into Smooth Mail to that exact message.
                    if let Some(m) = self.st.mail.messages.iter().find(|m| {
                        n.app.eq_ignore_ascii_case("Mail")
                            && ((!n.title.is_empty() && (m.from_name.eq_ignore_ascii_case(&n.title) || m.subject.eq_ignore_ascii_case(&n.title)))
                                || (!n.body.is_empty() && m.subject.eq_ignore_ascii_case(&n.body)))
                    }) {
                        let (acct, uid) = (m.account.clone(), m.uid);
                        self.act(Act::MailOpenAccount(acct, uid), at);
                        return;
                    }
                    // 3. Precise Windows notification activation (matches sender/conversation window, then app window, then AUMID launch).
                    self.expect();
                    self.close(false);
                    util::thread("activate-note", move || {
                        let _ = notify::activate_note(&n);
                    });
                }
            }
            Act::ToggleNoteGroup(key) => {
                if !self.st.expanded_note_groups.remove(&key) {
                    self.st.expanded_note_groups.insert(key);
                }
                self.dirty |= topic::NOTES | topic::VIEW;
            }
            Act::NoteDismissGroup(key) => self.dismiss_group(&key),
            Act::NoteDismiss(id) => self.dismiss(id),
            Act::NotesClear => self.clear_all_notes(),
            Act::CopyCode => {
                if let Some(c) = self.st.code.clone() {
                    if self.copy(&c.digits) {
                        let now = Instant::now();
                        self.st.code = Some(Code {
                            copied: true,
                            copied_at: Some(now),
                            compact: c.compact,
                            until: now + Duration::from_millis(3800),
                            ..c
                        });
                        self.dirty |= topic::PILL;
                    }
                }
            }

            Act::Day(d) | Act::SelectDay(d) => {
                self.st.day = d;
                self.st.selected_day = d;
                self.dirty |= topic::VIEW | topic::AGENDA;
            }
            Act::Month => {
                self.st.month ^= true;
                self.dirty |= topic::VIEW;
            }
            Act::EventDelete(i) => {
                if i < self.st.own.len() {
                    self.st.own.remove(i);
                }
                self.events_changed();
            }
            Act::Field(f) => self.set_field(Some(f)),
            Act::Submit(f) => self.submit(f),
            Act::Result(i) => {
                if let Some(h) = self.st.results.get(i).cloned() {
                    self.act(h.act, at);
                }
            }

            Act::Session(s) => {
                self.close(false);
                self.save_sync();
                match s {
                    Session::Lock => util::session::lock(),
                    Session::Sleep => util::session::sleep(),
                    Session::SignOut => util::session::sign_out(),
                    Session::Restart => util::session::restart(),
                    Session::ShutDown => util::session::shut_down(),
                }
            }

            Act::Wifi(on) => {
                self.st.net.wifi = Some(on);
                let _ = self.to.net.send(net::Cmd::WifiPower(on));
                if on {
                    self.after(Tick::Rescan, 0);
                }
                self.dirty |= topic::NET;
            }
            Act::RefreshWifi => self.after(Tick::Rescan, 0),
            Act::Bluetooth(on) => {
                self.st.net.bluetooth = Some(on);
                let _ = self.to.net.send(net::Cmd::BluetoothPower(on));
                self.dirty |= topic::NET;
            }
            Act::Connect(ssid, ask) => {
                if ask {
                    self.st.drafts.insert(Field::WifiPassword, TextBox::default());
                    self.st.wifi_ask = Some(ssid);
                    self.set_field(Some(Field::WifiPassword));
                    self.dirty |= topic::VIEW;
                } else {
                    self.st.wifi_ask = None;
                    let _ = self.to.net.send(net::Cmd::Connect(ssid, None));
                }
            }
            Act::Disconnect => {
                let _ = self.to.net.send(net::Cmd::Disconnect);
            }
            Act::Output(id) => {
                self.st.sound.device.clone_from(&id);
                let _ = self.to.audio.send(audio::Cmd::Device(id));
                self.dirty |= topic::SOUND;
            }
            Act::Mixer => {
                self.st.mixer ^= true;
                let _ = self.to.audio.send(audio::Cmd::Watch(self.st.mixer));
                self.dirty |= topic::SOUND | topic::VIEW;
            }
            Act::Mute => {
                self.st.sound.muted ^= true;
                let _ = self.to.audio.send(audio::Cmd::ToggleMute);
                self.dirty |= topic::SOUND;
            }
            Act::MuteApp(exe, on) => {
                for s in self.st.sound.sessions.iter_mut().filter(|s| s.exe == exe) {
                    s.muted = on;
                }
                let _ = self.to.audio.send(audio::Cmd::SessionMute(exe, on));
                self.dirty |= topic::SOUND;
            }
            Act::Mode(m) => {
                self.st.mode = Some(m);
                self.send_power(power::Pick::Mode(m));
                self.dirty |= topic::POWER;
            }
            Act::Plan(id) => {
                self.st.plans.iter_mut().for_each(|p| p.active = p.id == id);
                self.send_power(power::Pick::Plan(id));
                self.dirty |= topic::POWER;
            }

            Act::Tray(i) => {
                let again = self.tray_click.take().is_some_and(|(k, t)| k == i && t.elapsed() < tray::double_click_time());
                if !again {
                    self.tray_click = Some((i, Instant::now()));
                    self.later(Tick::TrayClick, tray::double_click_time().as_millis() as u64);
                }
                self.tray_icon(i, at, if again { tray::Click::Double } else { tray::Click::Left });
            }
            Act::TrayMenu(i) => self.open_menu(What::Menu(Menu::TrayApp(i)), at.monitor, at.x, at.y),

            Act::Wallpaper(p) => util::thread("set wallpaper", move || {
                wallpaper::set(&p);
            }),
            Act::ScreenDay(d) => {
                self.st.screen_day = d.clamp(-59, 0);
                self.dirty |= topic::VIEW | topic::SCREEN;
            }
            Act::Url(u) => {
                self.expect();
                self.close(false);
                let shot = u.starts_with("ms-screenclip:");
                if shot {
                    lumo_platform::keys::mark_snip();
                }
                util::thread("open", move || {
                    if shot {
                        // Our own panel should not be in the picture.
                        std::thread::sleep(Duration::from_millis(350));
                        lumo_platform::keys::mark_snip();
                    }
                    util::open(&u);
                });
            }
            Act::Reveal(p) => {
                self.expect();
                self.close(false);
                util::thread("open", move || util::reveal(&p));
            }
            Act::Copy(t) => {
                if self.copy(&t) {
                    self.close(true);
                    self.say(tr("Copied"), &t);
                }
            }
            Act::Town(t) => {
                self.st.drafts.insert(Field::Town, TextBox::default());
                self.set_field(None);
                self.set(|c| c.weather.town = Some(t));
            }
            Act::RefreshWeather => {
                jobs::weather(&self.link, self.st.cfg.weather.town.as_ref());
            }
            Act::Set(f) => self.set(|c| f(c)),
            Act::ThemeTarget(part) => {
                self.st.theme_target = part;
                self.dirty |= topic::VIEW;
            }
            Act::SetTheme(part, theme) => {
                self.set(|c| c.look.set_theme(part, theme));
            }
            Act::SetThemeGlobal(theme) => {
                self.st.theme_target = lumo_core::config::ThemePart::Everywhere;
                self.set(|c| c.look.set_theme(lumo_core::config::ThemePart::Everywhere, theme));
            }
            Act::ResetPartTheme(part) => {
                self.set(|c| c.look.reset_part(part));
            }
            Act::SetMusicStyle(style) => {
                self.set(|c| c.look.music_style = style);
            }
            Act::SelectSettingsPanel(key) => {
                self.st.settings_panel_pick = key;
                self.dirty |= topic::VIEW;
            }
            Act::SetPanelStyle(panel_key, style) => {
                self.set(|c| c.look.set_panel_style(&panel_key, style));
            }
            Act::WallSelect(preset) => {
                self.set(|c| {
                    c.look.wallpaper.preset = preset;
                    if preset == lumo_core::config::WallpaperPreset::System {
                        c.look.wallpaper.live = false;
                    }
                });
                if let Some(scene) = crate::ui::wall_scene_for(preset) {
                    if self.st.cfg.look.wallpaper.live {
                        self.sync_live_wallpaper();
                    } else {
                        self.destroy_live_wallpaper();
                        let (w, h) = wallpaper::primary_physical_size();
                        jobs::apply_static_wall(&self.link, scene, w, h);
                    }
                } else {
                    self.destroy_live_wallpaper();
                    let link = self.link.clone();
                    util::thread("wall-restore", move || {
                        let _ = wallpaper::restore_original_wallpaper();
                        link.send(crate::jobs::Msg::WallpaperRestored(wallpaper::has_original_wallpaper()));
                    });
                }
            }
            Act::WallToggleLive => {
                self.set(|c| {
                    c.look.wallpaper.live ^= true;
                    if c.look.wallpaper.live && !c.look.wallpaper.preset.is_scene() {
                        c.look.wallpaper.preset = lumo_core::config::WallpaperPreset::ObsidianSilk;
                    }
                });
                if self.st.cfg.look.wallpaper.live {
                    self.sync_live_wallpaper();
                } else {
                    self.destroy_live_wallpaper();
                    if let Some(scene) = crate::ui::wall_scene_for(self.st.cfg.look.wallpaper.preset) {
                        let (w, h) = wallpaper::primary_physical_size();
                        jobs::apply_static_wall(&self.link, scene, w, h);
                    }
                }
            }
            Act::WallSetSpeed(speed) => {
                let s = speed.clamp(lumo_core::config::WallpaperCfg::LIVE_SPEED_MIN, lumo_core::config::WallpaperCfg::LIVE_SPEED_MAX);
                self.set(|c| c.look.wallpaper.live_speed = s);
                if self.st.cfg.look.wallpaper.live {
                    self.sync_live_wallpaper();
                }
            }
            Act::WallTogglePauseCovered => {
                self.set(|c| c.look.wallpaper.pause_when_covered ^= true);
                self.update_live_wallpaper_pause();
            }
            Act::Autostart(on) => {
                if let Err(e) = crate::install::set_autostart(on) {
                    self.say(tr("That did not work"), &e.message());
                }
                self.st.autostart = crate::install::autostart();
                self.dirty |= topic::VIEW;
            }
            Act::Claude(to) => {
                let done = if to == Claude::Code { crate::install::claude_setup() } else { crate::install::claude_undo() };
                match &done {
                    Ok(()) if to == Claude::Code => self.say("Claude Code", tr("Connected. The limits appear after its next answer.")),
                    Ok(()) => {}
                    Err(e) => self.say(tr("That did not work"), e),
                }
                if done.is_ok() || to == Claude::Off {
                    self.set(|c| c.ai.claude = to != Claude::Off);
                }
                self.after(Tick::Limits, 0);
                self.st.claude_ready = crate::install::claude_ready();
                self.dirty |= topic::VIEW | topic::LIMITS;
            }
            Act::LookForUpdate => self.look_for_update(),
            Act::Update => {
                if let (Some(r), false) = (self.st.update.newer().cloned(), self.st.update.busy()) {
                    self.st.update.stage = Stage::Fetching(0.0);
                    self.st.update_dismissed = false;
                    self.dirty |= topic::UPDATE | topic::PILL | topic::VIEW;
                    crate::update::fetch(&self.link, r, self.run.trial);
                }
                if self.panel() != Some(&What::Update) {
                    self.open(What::Update, Some(at.monitor), None);
                }
            }
            Act::UpdateDismiss => self.dismiss_update(),
            Act::ChangelogOpen => self.open(What::Changelog, Some(at.monitor), None),
            Act::ChangelogDismiss => {
                self.dismiss_changelog();
                if self.panel() == Some(&What::Changelog) {
                    self.close(true);
                }
            }
            Act::PanelBack => {
                if self.panel() == Some(&What::Voice) && self.st.voice.page == VoicePage::Fx {
                    self.st.voice.page = VoicePage::Mixer;
                    self.dirty |= topic::VIEW;
                } else if let Some(prev) = self.st.panel_back.pop() {
                    if self.st.panel_back.is_empty() && !matches!(prev, What::Vault | What::Accounts | What::Shelf | What::Voice) {
                        self.st.panel_anchor = None;
                    }
                    self.open_with_history(prev, Some(at.monitor), None, false);
                } else if let Some(cur) = self.panel().cloned() {
                    let home_sub = matches!(
                        cur,
                        What::Shelf
                            | What::Clips
                            | What::Mail
                            | What::Weather
                            | What::Disk
                            | What::Tools
                            | What::Calc
                            | What::Convert
                            | What::Spaces
                            | What::EditSpace
                            | What::Habits
                            | What::Notes
                            | What::Vault
                            | What::Accounts
                            | What::Ai
                            | What::Voice
                            | What::Music
                            | What::Widget(_)
                            | What::Call
                            | What::Update
                            | What::Changelog
                            | What::Uninstall
                    );
                    if home_sub {
                        self.st.panel_anchor = None;
                        self.open_with_history(What::Home, Some(at.monitor), None, false);
                    } else if matches!(cur, What::Quick(q) if q != Quick::Main) || cur == What::Background {
                        self.st.panel_anchor = None;
                        self.open_with_history(What::Quick(Quick::Main), Some(at.monitor), None, false);
                    } else {
                        self.close(true);
                    }
                } else {
                    self.close(true);
                }
            }
            Act::OpenVoice => {
                let target = What::Voice;
                if self.is_open(&target, at.monitor) {
                    self.close(true);
                } else {
                    self.open(target, Some(at.monitor), None);
                }
            }
            Act::VoiceTogglePower => {
                let next = !self.st.cfg.voice.enabled;
                self.st.cfg.voice.enabled = next;
                if next {
                    self.start_voice_engine();
                } else {
                    self.stop_voice_engine();
                }
                self.save_voice_debounced();
            }
            Act::VoiceToggleFxMaster => {
                self.st.cfg.voice.fx_enabled ^= true;
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::WeatherMenuToggle => {
                self.st.weather_menu ^= true;
                self.dirty |= topic::VIEW;
            }
            Act::WeatherToggleUnits => {
                self.set(|c| {
                    c.weather.units = match c.weather.units {
                        lumo_core::config::Units::Celsius => lumo_core::config::Units::Fahrenheit,
                        lumo_core::config::Units::Fahrenheit => lumo_core::config::Units::Celsius,
                    };
                });
                self.dirty |= topic::VIEW | topic::CLOCK;
            }
            Act::TasksOpenTab(tab) => {
                if self.st.tasks_mgr.tab != tab {
                    let ord = |t| match t {
                        TaskTab::Processes => 0,
                        TaskTab::Performance => 1,
                        TaskTab::Startup => 2,
                        TaskTab::Details => 3,
                        TaskTab::Services => 4,
                    };
                    self.st.page_swipe_dir = if ord(tab) > ord(self.st.tasks_mgr.tab) { 1 } else { -1 };
                    self.st.tasks_mgr.tab = tab;
                    self.st.tasks_mgr.ctx_menu = None;
                    match tab {
                        TaskTab::Startup => {
                            self.cancel(Tick::Tasks);
                            if self.st.startup_apps.is_empty() {
                                jobs::startup(&self.link);
                            }
                        }
                        TaskTab::Services => {
                            self.refresh_tasks_snapshot();
                            self.after(Tick::Tasks, 5000);
                        }
                        TaskTab::Performance => self.after(Tick::Tasks, 1500),
                        TaskTab::Processes | TaskTab::Details => self.after(Tick::Tasks, 2500),
                    }
                    self.dirty |= topic::VIEW;
                }
            }
            Act::TasksSelectPerf(kind) => {
                self.st.tasks_mgr.perf_kind = kind;
                self.dirty |= topic::VIEW;
            }
            Act::TasksSortBy(sort) => {
                if self.st.tasks_mgr.sort == sort {
                    self.st.tasks_mgr.sort_asc ^= true;
                } else {
                    self.st.tasks_mgr.sort = sort;
                    self.st.tasks_mgr.sort_asc = sort == TaskSort::Name;
                }
                self.dirty |= topic::VIEW;
            }
            Act::TasksToggleGroup(key) => {
                if !self.st.tasks_mgr.expanded.remove(&key) {
                    self.st.tasks_mgr.expanded.insert(key);
                }
                self.dirty |= topic::VIEW;
            }
            Act::TasksSelectGroup(key) => {
                self.st.tasks_mgr.selected_group = Some(key);
                self.st.tasks_mgr.selected_pid = None;
                self.st.tasks_mgr.ctx_menu = None;
                self.dirty |= topic::VIEW;
            }
            Act::TasksSelectPid(pid) => {
                self.st.tasks_mgr.selected_pid = Some(pid);
                self.st.tasks_mgr.ctx_menu = None;
                self.dirty |= topic::VIEW;
            }
            Act::TasksSelectService(name) => {
                self.st.tasks_mgr.selected_service = Some(name);
                self.st.tasks_mgr.ctx_menu = None;
                self.dirty |= topic::VIEW;
            }
            Act::TasksToggleSimple => {
                self.st.tasks_mgr.simple_view ^= true;
                self.st.tasks_mgr.ctx_menu = None;
                self.dirty |= topic::VIEW;
            }
            Act::TasksToggleOnTop => {
                self.st.tasks_mgr.always_on_top ^= true;
                self.dirty |= topic::VIEW;
            }
            Act::TasksRunAsAdmin => {
                taskmgr::relaunch_as_admin();
            }
            Act::TasksEndSelected => {
                match self.st.tasks_mgr.tab {
                    TaskTab::Processes => {
                        if let Some(pid) = self.st.tasks_mgr.selected_pid.take() {
                            taskmgr::end_task(pid);
                        } else if let Some(key) = self.st.tasks_mgr.selected_group.take() {
                            if let Some(pids) = self.st.tasks_mgr.snapshot.as_ref().and_then(|s| s.groups.iter().find(|g| g.key == key).map(|g| g.pids.clone())) {
                                taskmgr::end_tree(&pids);
                            }
                        }
                        self.refresh_tasks_snapshot();
                    }
                    TaskTab::Details => {
                        if let Some(pid) = self.st.tasks_mgr.selected_pid.take() {
                            taskmgr::end_task(pid);
                            self.refresh_tasks_snapshot();
                        }
                    }
                    TaskTab::Services => {
                        if let Some(name) = self.st.tasks_mgr.selected_service.clone() {
                            let _ = taskmgr::stop_service(&name);
                            self.refresh_tasks_snapshot();
                        }
                    }
                    _ => {}
                }
            }
            Act::TasksEndPid(pid) => {
                self.st.tasks_mgr.ctx_menu = None;
                taskmgr::end_task(pid);
                self.refresh_tasks_snapshot();
            }
            Act::TasksEndTree(pids) => {
                self.st.tasks_mgr.ctx_menu = None;
                taskmgr::end_tree(&pids);
                self.refresh_tasks_snapshot();
            }
            Act::TasksToggleEfficiency(pid) => {
                self.st.tasks_mgr.ctx_menu = None;
                let was = self
                    .st
                    .tasks_mgr
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.groups.iter().flat_map(|g| g.children.iter()).find(|c| c.pid == pid))
                    .is_some_and(|c| c.efficiency);
                let next = !was;
                taskmgr::set_efficiency_mode(pid, next);
                if let Ok(mut g) = self.tasks_sampler.lock() {
                    if let Some(s) = g.as_mut() {
                        s.mark_efficiency(pid, next);
                    }
                }
                self.refresh_tasks_snapshot();
            }
            Act::TasksCyclePriority(pid) => {
                self.st.tasks_mgr.ctx_menu = None;
                let cur = self
                    .st
                    .tasks_mgr
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.groups.iter().flat_map(|g| g.children.iter()).find(|c| c.pid == pid))
                    .map_or(taskmgr::ProcPriority::Normal, |c| c.priority);
                let next = cur.next();
                taskmgr::set_priority(pid, next);
                self.say(tr("Priority"), next.label());
                self.refresh_tasks_snapshot();
            }
            Act::TasksOpenLocation(path) => {
                self.st.tasks_mgr.ctx_menu = None;
                taskmgr::open_file_location(&path);
            }
            Act::TasksSearchOnline(name) => {
                self.st.tasks_mgr.ctx_menu = None;
                let url = format!("https://www.google.com/search?q={}", lumo_core::search::encode(&format!("{name} windows process")));
                util::open(&url);
            }
            Act::TasksCopyPath(path) => {
                self.st.tasks_mgr.ctx_menu = None;
                if !path.is_empty() {
                    self.copy(&path);
                    self.say(tr("Copied"), &path);
                }
            }
            Act::TasksServiceAction(name, op) => {
                self.st.tasks_mgr.ctx_menu = None;
                let ok = match op {
                    ServiceOp::Start => taskmgr::start_service(&name),
                    ServiceOp::Stop => taskmgr::stop_service(&name),
                    ServiceOp::Restart => taskmgr::restart_service(&name),
                };
                if !ok {
                    self.say(tr("Services"), tr("Run as admin"));
                }
                self.refresh_tasks_snapshot();
            }
            Act::TasksCtxMenu(menu) => {
                self.st.tasks_mgr.ctx_menu = menu;
                self.dirty |= topic::VIEW;
            }
            Act::VoiceSelectPreset(id) => {
                if self.st.cfg.voice.select_preset(&id) {
                    self.push_voice_live();
                    self.save_voice_debounced();
                }
            }
            Act::VoiceSavePresetStart => {
                self.st.voice.creating_preset = true;
                self.st.drafts.insert(Field::VoicePresetName, TextBox::default());
                self.set_field(Some(Field::VoicePresetName));
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Act::VoiceSavePresetSubmit => {
                let name = self.st.draft(Field::VoicePresetName).trim().to_string();
                if !name.is_empty() {
                    self.st.cfg.voice.save_custom_preset(&name);
                    self.save_voice_debounced();
                }
                self.st.voice.creating_preset = false;
                self.st.drafts.remove(&Field::VoicePresetName);
                self.set_field(None);
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Act::VoiceSavePresetCancel => {
                self.st.voice.creating_preset = false;
                self.st.drafts.remove(&Field::VoicePresetName);
                self.set_field(None);
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Act::VoiceDeletePreset(id) => {
                if let Some(removed) = self.st.cfg.voice.delete_preset(&id) {
                    self.arm_undo(UndoKind::VoicePreset(removed), tr("Preset deleted"));
                    self.push_voice_live();
                    self.save_voice_debounced();
                }
            }
            Act::VoiceRestoreDefaultPresets => {
                self.st.cfg.voice.restore_default_presets();
                self.save_voice_debounced();
                self.dirty |= topic::VIEW;
            }
            Act::VoiceSetPage(page) => {
                self.st.voice.page = page;
                self.dirty |= topic::VIEW;
            }
            Act::VoiceSetMixerSlide(slide) => {
                if self.st.voice.mixer_slide != slide {
                    self.st.page_swipe_dir = if slide == VoiceMixerSlide::Outputs { 1 } else { -1 };
                    self.st.voice.mixer_slide = slide;
                    self.dirty |= topic::VIEW;
                }
            }
            Act::VoiceSetTab(tab) => {
                self.st.voice.section = tab;
                self.dirty |= topic::VIEW;
            }
            Act::VoiceSetDsp(f) => {
                self.edit_voice_dsp(|d| f(d));
            }
            Act::VoiceTonePad(tx, ty) => {
                self.edit_voice_dsp(|d| {
                    d.tone_x = tx.clamp(-1.0, 1.0);
                    d.tone_y = ty.clamp(0.0, 1.0);
                });
            }
            Act::VoiceTonePadReset => {
                self.edit_voice_dsp(|d| {
                    d.tone_x = 0.0;
                    d.tone_y = 0.0;
                });
            }
            Act::VoicePttToggle => {
                self.st.cfg.voice.ptt_enabled ^= true;
                self.st.voice_ptt_capturing = false;
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoicePttCaptureStart => {
                self.st.voice_ptt_capturing ^= true;
                self.dirty |= topic::VIEW;
            }
            Act::VoicePttReleaseMs(ms) => {
                self.st.cfg.voice.ptt_release_ms = ms.clamp(20, 1500);
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceFxBool(field, val) => {
                self.edit_voice_dsp(|d| match field {
                    FxField::CompAutoMakeup => d.comp_auto_makeup = val,
                    FxField::EarDestroyer => d.fun_fx.ear_destroyer = val,
                    FxField::Autotune => d.fun_fx.autotune = val,
                    FxField::PitchShift => {
                        d.fun_fx.pitch_shift = val;
                        if !val {
                            d.pitch_semitones = 0.0;
                        }
                    }
                    FxField::Robot => d.fun_fx.robot = val,
                    FxField::Megaphone => d.fun_fx.megaphone = val,
                    FxField::Reverb => d.fun_fx.reverb = val,
                    FxField::Bitcrush => d.fun_fx.bitcrush = val,
                    FxField::Chopper => d.fun_fx.chopper = val,
                    FxField::Chorus => d.fun_fx.chorus = val,
                    FxField::Flanger => d.fun_fx.flanger = val,
                    FxField::AlienWah => d.fun_fx.alien_wah = val,
                    _ => {}
                });
            }
            Act::VoiceFxFloat(field, val) => {
                self.edit_voice_dsp(|d| match field {
                    FxField::GateHoldMs => d.gate_hold_ms = val.clamp(5.0, 400.0),
                    FxField::GateReleaseMs => d.gate_release_ms = val.clamp(20.0, 600.0),
                    FxField::AiNoiseStrength => {
                        let s = val.clamp(0.0, 1.0);
                        d.ai_noise_strength = s;
                        d.denoise_strength = s;
                    }
                    FxField::EarDestroyerAmt => d.fun_fx.ear_destroyer_amt = val.clamp(0.0, 1.0),
                    FxField::AutotuneSpeed => d.fun_fx.autotune_speed = val.clamp(0.0, 1.0),
                    FxField::PitchSemitones => {
                        let s = val.clamp(-40.0, 40.0);
                        d.fun_fx.pitch_semitones = s;
                        d.pitch_semitones = 0.0;
                    }
                    FxField::RobotFreq => d.fun_fx.robot_freq = val.clamp(60.0, 400.0),
                    FxField::RobotMix => d.fun_fx.robot_mix = val.clamp(0.0, 1.0),
                    FxField::MegaphoneDrive => d.fun_fx.megaphone_drive = val.clamp(0.0, 1.0),
                    FxField::ReverbSize => d.fun_fx.reverb_size = val.clamp(0.0, 1.0),
                    FxField::ReverbMix => d.fun_fx.reverb_mix = val.clamp(0.0, 1.0),
                    FxField::BitcrushAmt => d.fun_fx.bitcrush_amt = val.clamp(0.0, 1.0),
                    FxField::ChopperRate => d.fun_fx.chopper_rate = val.clamp(2.0, 32.0),
                    FxField::ChopperDepth => d.fun_fx.chopper_depth = val.clamp(0.0, 1.0),
                    FxField::ChorusDepth => d.fun_fx.chorus_depth = val.clamp(0.0, 1.0),
                    FxField::ChorusMix => d.fun_fx.chorus_mix = val.clamp(0.0, 1.0),
                    FxField::FlangerRate => d.fun_fx.flanger_rate = val.clamp(0.1, 8.0),
                    FxField::FlangerDepth => d.fun_fx.flanger_depth = val.clamp(0.0, 1.0),
                    FxField::AlienRate => d.fun_fx.alien_rate = val.clamp(0.3, 12.0),
                    FxField::AlienDepth => d.fun_fx.alien_depth = val.clamp(0.0, 1.0),
                    _ => {}
                });
            }
            Act::VoiceFxU8(field, val) => {
                self.edit_voice_dsp(|d| match field {
                    FxField::AutotuneKey => d.fun_fx.autotune_key = val.min(11),
                    FxField::AutotuneScale => d.fun_fx.autotune_scale = val.min(2),
                    _ => {}
                });
            }
            Act::VoiceToggleBus(bus) => {
                match bus {
                    0 => self.st.cfg.voice.send_a1 ^= true,
                    1 => self.st.cfg.voice.send_a2 ^= true,
                    2 => self.st.cfg.voice.send_b1 ^= true,
                    3 => self.st.cfg.voice.send_b2 ^= true,
                    _ => {}
                }
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceToggleMicMute => {
                self.st.cfg.voice.mic_mute ^= true;
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceToggleMicMono => {
                self.st.cfg.voice.mic_mono ^= true;
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceToggleAppBus(bus) => {
                match bus {
                    0 => self.st.cfg.voice.app_send_a1 ^= true,
                    1 => self.st.cfg.voice.app_send_b1 ^= true,
                    _ => {}
                }
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceSelectOutput { bus, id } => {
                match bus {
                    0 => self.st.cfg.voice.out_a1_device = id,
                    1 => self.st.cfg.voice.out_a2_device = id,
                    2 => self.st.cfg.voice.out_b1_device = id,
                    3 => self.st.cfg.voice.out_b2_device = id,
                    _ => {}
                }
                self.restart_voice_if_running();
                self.save_voice_debounced();
            }
            Act::VoiceToggleMonitor => {
                self.st.cfg.voice.send_a1 ^= true;
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceSetMonitorGain(g) => {
                self.st.cfg.voice.monitor_gain = g.clamp(0.0, 2.0);
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceSetInputGain(g) => {
                let lin = g.clamp(0.0, 2.0);
                self.st.cfg.voice.input_gain_db = if lin <= 1e-4 { -24.0 } else { (20.0 * lin.log10()).clamp(-24.0, 18.0) };
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceSelectInput(id) => {
                self.st.cfg.voice.input_device = id;
                self.restart_voice_if_running();
                self.save_voice_debounced();
            }
            Act::VoiceSelectVirtualOut(id) => {
                self.st.cfg.voice.out_b1_device = id;
                self.restart_voice_if_running();
                self.save_voice_debounced();
            }
            Act::VoiceSelectMonitorOut(id) => {
                self.st.cfg.voice.out_a1_device = id;
                self.restart_voice_if_running();
                self.save_voice_debounced();
            }
            Act::VoiceSelectRoutedApp(exe) => {
                self.st.cfg.voice.routed_app = exe.filter(|s| !s.trim().is_empty());
                self.restart_voice_if_running();
                self.save_voice_debounced();
            }
            Act::VoiceSetRoutedAppGain(g) => {
                self.st.cfg.voice.routed_app_gain = g.clamp(0.0, 1.5);
                self.push_voice_live();
                self.save_voice_debounced();
            }
            Act::VoiceRefreshDevices => {
                crate::jobs::voice_devices(&self.link);
            }
            Act::VoiceInstallVirtualCable => {
                util::thread("vb-cable-setup", || {
                    let _ = lumo_platform::voice::open_virtual_cable_setup();
                });
            }
            Act::ColorPicker => {
                self.close(false);
                crate::pick::colour(&self.link);
            }
            Act::Quit => self.quit(),
            Act::RestartExplorer => util::thread("explorer", || {
                let mut pids: Vec<u32> = taskbar::explorer_bars().into_iter().map(wins::pid).collect();
                pids.dedup();
                for p in pids {
                    wins::end(p);
                }
                // Windows usually starts it again by itself.
                std::thread::sleep(Duration::from_secs(3));
                if taskbar::explorer_bars().is_empty() {
                    util::run("explorer.exe", "", false);
                }
            }),
        }
    }

    fn windows_of(&self, id: &str, monitor: isize) -> Vec<isize> {
        self.st.windows_on(id, monitor).iter().map(|w| w.hwnd).collect()
    }
    /// A click on an app: start it, bring it forward, put it away, or go to its next window.
    fn app(&mut self, id: &str, monitor: isize) {
        let w = self.windows_of(id, monitor);
        let front = w.iter().position(|h| *h == self.st.active);
        let away = front.is_some_and(|i| self.st.wins.iter().any(|x| x.hwnd == w[i] && x.minimized));
        let Some(first) = w.first().copied() else {
            return self.launch(id.to_string(), false);
        };
        match front.filter(|_| !away) {
            Some(i) if w.len() == 1 => {
                self.close(false);
                self.animate_app_window(id, w[i], monitor, false);
                self.poke(id, Poke::Dip);
                wins::minimize(w[i]);
            }
            Some(_) => {
                let target = *w.last().unwrap();
                let was_min = self.st.wins.iter().any(|x| x.hwnd == target && x.minimized);
                self.close(false);
                self.poke(id, Poke::Hop(STEP));
                if was_min && self.animate_app_window(id, target, monitor, true) {
                    self.pending_activate = Some((target, Instant::now() + Duration::from_millis(115)));
                    self.later(Tick::Activate, 115);
                } else {
                    // The one at the very back comes next, so clicking again goes through all of them.
                    wins::activate(target);
                }
            }
            None => {
                let was_min = self.st.wins.iter().any(|x| x.hwnd == first && x.minimized);
                self.close(false);
                self.poke(id, Poke::Hop(STEP));
                if was_min && self.animate_app_window(id, first, monitor, true) {
                    self.pending_activate = Some((first, Instant::now() + Duration::from_millis(115)));
                    self.later(Tick::Activate, 115);
                } else {
                    wins::activate(first);
                }
            }
        }
    }
    fn launch(&mut self, id: String, admin: bool) {
        // 2.2-second per-app launch debounce prevents double-spawning slow Electron/browser apps
        // when the user clicks an icon twice before its first window appears.
        let key = id.trim().to_ascii_lowercase();
        let now = Instant::now();
        self.st.last_launch.retain(|_, at| now.saturating_duration_since(*at) < Duration::from_secs(10));
        if self
            .st
            .last_launch
            .get(&key)
            .is_some_and(|at| now.saturating_duration_since(*at) < Duration::from_millis(2200))
        {
            self.poke(&id, Poke::Hop(STEP));
            return;
        }
        self.st.last_launch.insert(key, now);
        self.expect();
        self.close(false);
        self.starts(&id);
        util::thread("launch", move || {
            apps::launch(&id, admin);
        });
    }
    fn timer(&mut self, secs: i64, focus: bool) {
        self.st.timer = Some(Timer { total: secs, ends: Instant::now() + Duration::from_secs(secs.max(1) as u64), paused: None, focus });
        self.cancel(Tick::Second);
        self.dirty |= topic::TIMER;
        if self.panel() == Some(&What::Start) {
            self.close(true);
        }
    }
    fn tray_icon(&mut self, i: usize, at: At, c: tray::Click) {
        // Keyboard users can have their pointer on an entirely different monitor.
        if let (Some(t), Some(screen)) = (self.st.tray.get(i).cloned(), self.screen(at.monitor)) {
            let point = |x: f32, y: f32| (screen.m.x + (x * screen.scale).round() as i32, screen.m.y + (y * screen.scale).round() as i32);
            let (x, y) = point(at.x, at.y);
            let ((left, top), (right, bottom)) = (point(at.from.x, at.from.y), point(at.from.right(), at.from.bottom()));
            // Some programs open their menu with the left button too.
            if c == tray::Click::Right || self.shown.panel.is_none() {
                self.begin_tray_menu(screen.input, t.hwnd, tray::owner_pid(&t));
            }
            tray::click(&t, c, x, y, RECT { left, top, right, bottom });
        }
    }
    pub fn copy(&self, t: &str) -> bool {
        // Automatic checks leave the user's clipboard alone.
        if self.run.hands_off {
            return true;
        }
        clipboard::write(self.link_host(), &clipboard::Clip::Text(t.into()))
    }
    fn todos_changed(&mut self) {
        self.unsaved.todos = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::LISTS;
    }
    fn events_changed(&mut self) {
        self.unsaved.own = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::AGENDA;
    }
    pub fn notes_changed(&mut self) {
        self.unsaved.notes = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::LISTS | topic::VIEW;
    }
    pub fn habits_changed(&mut self) {
        self.unsaved.habits = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::LISTS | topic::VIEW;
    }
    pub fn run_space(&mut self, idx: usize, monitor: isize) {
        let Some(space) = self.st.cfg.spaces.items.get(idx).cloned() else { return };
        let Some(screen) = self.screen(monitor).or_else(|| self.screens.first()) else { return };
        let m = screen.m.clone();
        let bar_h = if self.st.cfg.bar.hide == Hide::Never { (crate::layout::strip(&self.st) * screen.scale).round() as i32 } else { 0 };
        let work = match self.st.cfg.bar.edge {
            Edge::Bottom => rect(m.x as f32, m.y as f32, m.w as f32, (m.h - bar_h).max(200) as f32),
            Edge::Top => rect(m.x as f32, (m.y + bar_h) as f32, m.w as f32, (m.h - bar_h).max(200) as f32),
        };
        if space.dnd {
            if self.space_dnd_prev.is_none() {
                self.space_dnd_prev = Some(self.st.cfg.alerts.do_not_disturb);
            }
            if !self.st.cfg.alerts.do_not_disturb {
                self.set(|c| c.alerts.do_not_disturb = true);
            }
        }
        self.st.active_space = Some(space.id.clone());
        let targets: Vec<wins::SpaceTarget> = space
            .apps
            .iter()
            .map(|a| {
                let exe = self
                    .st
                    .app(&a.target)
                    .map(|app| app.target.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| if a.target.contains(":\\") { a.target.clone() } else { String::new() });
                wins::SpaceTarget {
                    target: a.target.clone(),
                    exe,
                    bounds: a.bounds.map(|[x, y, w, h]| rect(x, y, w, h)),
                }
            })
            .collect();
        let layout = match space.layout {
            SpaceLayout::Free => wins::SpaceLayout::Free,
            SpaceLayout::Halves => wins::SpaceLayout::Halves,
            SpaceLayout::Focus => wins::SpaceLayout::Focus,
            SpaceLayout::Thirds => wins::SpaceLayout::Thirds,
            SpaceLayout::Grid => wins::SpaceLayout::Grid,
        };
        let all_at_once = space.all_at_once;
        let keep_open = space.keep_open;
        self.expect();
        self.close(false);
        self.dirty |= topic::VIEW;
        if !targets.is_empty() {
            util::thread("space-run", move || {
                let _ = wins::launch_space(&targets, layout, work, all_at_once, keep_open);
            });
            self.after(Tick::Windows, 500);
            self.after(Tick::Windows, 1600);
        }
    }
    fn trigger_group_pop(&mut self, key: String) {
        self.st.group_pop_seq = self.st.group_pop_seq.wrapping_add(1).max(1);
        self.st.group_pop = Some((key, Instant::now() + Duration::from_millis(420)));
    }
    pub fn apply_start_drop(&mut self, app_id: String, from_group: Option<String>, target: StartDrop) {
        let mut pins = crate::views::start::pinned(&self.st);
        let mut groups = self.st.cfg.bar.start_groups.clone();
        let tiles = self.st.start_tile_rects.borrow().clone();
        let mut popped_key: Option<String> = None;

        // Helper: remove `app_id` from a group and auto-dissolve groups with <= 1 remaining app.
        let remove_from_group = |groups: &mut Vec<lumo_core::config::AppGroup>, pins: &mut Vec<String>, gid: &str, app: &str| -> bool {
            let mut dissolved = false;
            if let Some(pos) = groups.iter().position(|g| g.id == gid) {
                groups[pos].apps.retain(|a| a != app);
                if groups[pos].apps.len() <= 1 {
                    let leftover = groups.remove(pos).apps;
                    for a in leftover {
                        if !pins.contains(&a) {
                            pins.push(a);
                        }
                    }
                    dissolved = true;
                }
            }
            dissolved
        };

        match target {
            StartDrop::PullOutOfGroup(gid) => {
                let effective = if gid.is_empty() { from_group.as_deref().unwrap_or("") } else { gid.as_str() };
                let dissolved = remove_from_group(&mut groups, &mut pins, effective, &app_id);
                popped_key = Some(app_id.clone());
                if !pins.contains(&app_id) {
                    pins.push(app_id);
                }
                if dissolved && self.st.open_group.as_deref() == Some(effective) {
                    self.st.open_group = None;
                }
            }
            StartDrop::StackOn(idx) => {
                let Some((target_id, is_group, _)) = tiles.get(idx).cloned() else { return };
                if !is_group && target_id == app_id {
                    return;
                }
                if let Some(gid) = from_group.as_deref() {
                    if is_group && gid == target_id {
                        return;
                    }
                    if remove_from_group(&mut groups, &mut pins, gid, &app_id) && self.st.open_group.as_deref() == Some(gid) {
                        self.st.open_group = None;
                    }
                }
                pins.retain(|p| p != &app_id);
                if is_group {
                    if let Some(g) = groups.iter_mut().find(|g| g.id == target_id) {
                        if !g.apps.contains(&app_id) {
                            g.apps.push(app_id);
                        }
                    }
                    popped_key = Some(target_id);
                } else {
                    pins.retain(|p| p != &target_id);
                    let id = format!("grp-{}", util::now());
                    popped_key = Some(id.clone());
                    groups.push(lumo_core::config::AppGroup {
                        id,
                        name: tr("New group").into(),
                        apps: vec![target_id, app_id],
                    });
                }
            }
            StartDrop::Reorder(idx) => {
                if let Some(gid) = from_group.as_deref() {
                    if remove_from_group(&mut groups, &mut pins, gid, &app_id) && self.st.open_group.as_deref() == Some(gid) {
                        self.st.open_group = None;
                    }
                }
                let group_count = groups.len();
                let pin_idx = idx.saturating_sub(group_count).min(pins.len());
                if let Some(cur) = pins.iter().position(|p| p == &app_id) {
                    let to = pin_idx.min(pins.len().saturating_sub(1));
                    if cur != to {
                        lumo_core::layout::move_item(&mut pins, cur, to);
                    }
                } else {
                    pins.insert(pin_idx.min(pins.len()), app_id);
                }
            }
        }
        if let Some(key) = popped_key {
            self.trigger_group_pop(key);
        }
        self.set(|c| {
            c.bar.start_pins = Some(pins);
            c.bar.start_groups = groups;
        });
        self.dirty |= topic::VIEW;
    }
    pub fn end_space(&mut self) {
        self.st.active_space = None;
        if let Some(prev) = self.space_dnd_prev.take() {
            self.set(|c| c.alerts.do_not_disturb = prev);
        }
        self.dirty |= topic::VIEW;
    }
    pub fn load_note_drafts(&mut self) {
        let (title, body) = self
            .st
            .active_note
            .and_then(|id| self.st.quick_notes.iter().find(|n| n.id == id))
            .map_or_else(Default::default, |n| (n.title.clone(), n.body.clone()));
        self.st.drafts.insert(Field::NoteTitle, TextBox::new(&title));
        self.st.drafts.insert(Field::NoteBody, TextBox::new(&body));
    }
    pub fn sync_active_note(&mut self) {
        let title = self.st.draft(Field::NoteTitle).to_string();
        let body = self.st.draft(Field::NoteBody).to_string();
        if self.st.active_note.is_none() {
            if title.trim().is_empty() && body.trim().is_empty() {
                return;
            }
            let next_id = self.st.quick_notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
            self.st.quick_notes.insert(0, QuickNote { id: next_id, title, body, updated: util::now() });
            self.st.active_note = Some(next_id);
            self.notes_changed();
            return;
        }
        let Some(id) = self.st.active_note else { return };
        if let Some(n) = self.st.quick_notes.iter_mut().find(|n| n.id == id) {
            if n.title != title || n.body != body {
                n.title = title;
                n.body = body;
                n.updated = util::now();
                self.notes_changed();
            }
        }
    }

    /// Enter in a field, or the button next to it.
    pub fn submit(&mut self, f: Field) {
        let text = self.st.draft(f).trim().to_string();
        let clear = |a: &mut App| {
            a.st.drafts.insert(f, TextBox::default());
            a.dirty |= topic::EDIT;
        };
        match f {
            Field::Search | Field::Filter | Field::Clips => {}
            Field::Todo | Field::Agenda => {
                let today = self.st.today();
                // On another day's page a day has to be named only to mean a different one.
                let page = if f == Field::Agenda { self.st.day } else { today };
                let Some(e) = quickadd::parse(&text, today, page) else { return };
                let day = e.day;
                match (f, e.minutes) {
                    (Field::Todo, None) => {
                        let next_id = self.st.todos.iter().map(|t| t.id).max().unwrap_or(0) + 1;
                        self.st.todos.push(Todo { id: next_id, text: e.title, done: false, day });
                        self.todos_changed();
                    }
                    (_, m) => {
                        self.st.own.push(OwnEvent { title: e.title, start: day.at(m.unwrap_or(0)) });
                        self.events_changed();
                        if f == Field::Todo {
                            self.st.day = day;
                        }
                    }
                }
                clear(self);
            }
            Field::Timer => {
                if let Some(s) = quickadd::duration(&text) {
                    clear(self);
                    self.set_field(None);
                    self.timer(s, false);
                }
            }
            Field::WifiPassword => {
                if let Some(ssid) = self.st.wifi_ask.take() {
                    let _ = self.to.net.send(net::Cmd::Connect(ssid, Some(self.st.draft(f).to_string())));
                }
                clear(self);
                self.set_field(None);
                self.dirty |= topic::VIEW;
            }
            Field::Town => {
                if let Some(t) = self.st.towns.first().cloned() {
                    clear(self);
                    self.set_field(None);
                    self.set(|c| c.weather.town = Some(t));
                }
            }
            Field::Calendar => {
                let url = text.replacen("webcal://", "https://", 1);
                if url.starts_with("http://") {
                    self.say(tr("Only addresses that start with https:// work"), "");
                } else if url.starts_with("https://") {
                    clear(self);
                    self.set_field(None);
                    self.set(|c| {
                        if !c.feeds.calendars.contains(&url) {
                            c.feeds.calendars.push(url)
                        }
                    });
                }
            }
            Field::Limits => {
                // Explorer copies paths in quotes.
                let from = text.trim().trim_matches('"').to_string();
                if from.starts_with("http://") {
                    self.say(tr("Only addresses that start with https:// work"), "");
                } else if from.starts_with("https://") || std::path::Path::new(&from).is_file() {
                    clear(self);
                    self.set_field(None);
                    self.set(|c| {
                        if !c.ai.sources.contains(&from) {
                            c.ai.sources.push(from)
                        }
                    });
                } else if !from.is_empty() {
                    self.say(tr("There is no such file"), &from);
                }
            }
            Field::Convert => {
                let at = self.keyboard();
                self.act(Act::ConvertCopy, at);
            }
            Field::NoteTitle => {
                self.sync_active_note();
                self.set_field(Some(Field::NoteBody));
            }
            Field::NoteBody => {
                self.st.drafts.entry(Field::NoteBody).or_default().insert_newline();
                self.sync_active_note();
                self.dirty |= topic::EDIT | topic::VIEW;
            }
            Field::MailEmail => {
                let email = self.st.draft(Field::MailEmail).trim().to_string();
                if !email.is_empty() && self.st.mail.provider.is_none() {
                    self.st.mail.provider = Some(lumo_platform::mail::Provider::infer(&email));
                }
                self.set_field(Some(Field::MailPassword));
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Field::MailPassword | Field::MailHost | Field::MailPort => {
                self.mail_connect();
            }
            Field::SpaceName => {
                let at = self.keyboard();
                self.act(Act::SpaceDraftSave, at);
            }
            Field::SpaceApp => {
                if !text.is_empty() {
                    let target = lumo_core::search::as_url(&text).unwrap_or_else(|| text.clone());
                    clear(self);
                    let at = self.keyboard();
                    self.act(Act::SpaceDraftToggleApp(target), at);
                }
            }
            Field::Habit => {
                if !text.is_empty() {
                    clear(self);
                    let at = self.keyboard();
                    self.act(Act::HabitAdd(text), at);
                }
            }
            Field::GroupName => {
                self.set_field(None);
            }
            Field::MailReply => {
                let at = self.keyboard();
                self.act(Act::MailReplySend, at);
            }
            Field::MailForwardTo => {
                self.set_field(Some(Field::MailForwardNote));
                self.dirty |= topic::MAIL | topic::EDIT;
            }
            Field::MailForwardNote => {
                let at = self.keyboard();
                self.act(Act::MailForwardSend, at);
            }
            Field::AiLabel | Field::AiHandle | Field::AiSecret | Field::AiEndpoint => {
                let at = self.keyboard();
                self.act(Act::AiConnectSubmit, at);
            }
            Field::VaultPassword | Field::VaultEmail | Field::VaultServer | Field::VaultLabel | Field::VaultApiClient | Field::VaultApiSecret => {
                let at = self.keyboard();
                if let Some(id) = self.st.vault.unlock_target.clone() {
                    self.act(Act::VaultUnlockBitwarden(id), at);
                } else if self.st.vault.adding == Some(lumo_core::config::VaultProvider::Bitwarden) {
                    self.act(Act::VaultConnectBitwarden, at);
                } else if self.st.vault.adding == Some(lumo_core::config::VaultProvider::ProtonPass) {
                    self.act(Act::VaultConnectProtonCli, at);
                }
            }
            Field::Vault2FA => {
                let at = self.keyboard();
                if let Some((id, _)) = self.st.vault.two_factor_account.clone() {
                    self.act(Act::VaultSubmit2FA(id), at);
                }
            }
            Field::VaultSearch => self.set_field(None),
            Field::VoicePresetName => {
                let at = self.keyboard();
                self.act(Act::VoiceSavePresetSubmit, at);
            }
            Field::BarGroupName => {
                if let Some(What::BarGroup(gid)) = self.panel().cloned() {
                    let name = self.st.draft(Field::BarGroupName).trim().to_string();
                    if !name.is_empty() {
                        let at = self.keyboard();
                        self.act(Act::BarGroupRename(gid, name), at);
                    }
                }
                self.set_field(None);
            }
            Field::EditorText => {
                self.commit_editor_text();
            }
            Field::Name | Field::Font | Field::Accent | Field::Github | Field::SettingsSearch | Field::TasksSearch => self.set_field(None),
        }
    }
    /// Fields that hold a setting take effect when they are left.
    pub fn commit_field(&mut self) {
        let Some(f) = self.st.field else { return };
        let t = self.st.draft(f).trim().to_string();
        match f {
            Field::Name => self.set(|c| c.general.name = t),
            Field::Font => self.set(|c| c.look.font = t),
            Field::Accent => {
                if t.is_empty() || t.eq_ignore_ascii_case("windows") || lumo_core::color::Color::parse(&t).is_some() {
                    let v = if t.is_empty() {
                        String::new()
                    } else if t.eq_ignore_ascii_case("windows") {
                        "windows".into()
                    } else {
                        lumo_core::color::Color::parse(&t).map_or_else(String::new, |c| c.hex())
                    };
                    self.set(|c| c.look.accent = v);
                }
            }
            Field::NoteTitle | Field::NoteBody => self.sync_active_note(),
            Field::Github => {
                // A pasted address of the profile is fine too.
                let name = t.trim_end_matches('/').rsplit(['/', '@']).next().unwrap_or("").to_string();
                self.set(|c| c.feeds.github = name)
            }
            _ => {}
        }
    }

    /// The colour under the pointer, and the click that takes it.
    pub fn picked(&mut self, p: Option<(lumo_core::color::Color, i32, i32, bool)>) {
        self.shown.picker = None;
        self.dirty |= topic::VIEW;
        let Some((c, x, y, taken)) = p else { return };
        let hex = c.hex();
        if taken {
            self.copy(&hex);
            self.keep(StashKind::Text(hex.clone()));
            self.say(tr("Copied"), &hex);
        } else {
            self.cursor_tip(hex, x, y);
        }
    }

    /// To-dos ticked off before today have done their duty.
    pub fn tidy(&mut self) {
        let today = self.st.today();
        self.st.todos.retain(|t| !(t.done && t.day < today));
        let old = self.st.now - 90 * 86400;
        self.st.own.retain(|e| e.start > old);
    }
}

fn space_icon_name(icon: SpaceIcon) -> &'static str {
    match icon {
        SpaceIcon::Work => "Work",
        SpaceIcon::Code => "Code",
        SpaceIcon::Study => "Study",
        SpaceIcon::Web => "Web",
        SpaceIcon::Gaming => "Gaming",
        SpaceIcon::Create => "Create",
        SpaceIcon::Music => "Music",
        SpaceIcon::Evening => "Evening",
    }
}
