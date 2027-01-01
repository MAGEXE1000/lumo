//! Built-in Native Task Manager (`What::Tasks`):
//! - Calm dark-obsidian / porcelain-glass surface matching Lumo's Design Law
//! - Left rail: `Processes`, `Performance`, `Startup`, `Details`, `Services` + `Run as admin`, `Simple view`, `Always on top`
//! - Top bar: `Name, :port, file` live search + coral-red `× End task` pill + Simple view & Close buttons
//! - Processes: aggregate CPU/Memory/Disk/GPU headers with sort caret, `Apps` & `Background` expandable groups,
//!   real high-res app icons, child PID rows, and crisp right-click floating action menu
//! - Performance: 5 mini-waveform sparklines (`CPU`, `Memory`, `Disk`, `Network`, `GPU`) + 60-second detail graph + `Top consumers`
//! - Startup, Details (flat sortable PID table), and Services (`Start` / `Stop` / `Restart`)
use super::ai::fit_line;
use crate::state::*;
use crate::ui::*;
use lumo_compose::Align;
use lumo_core::color::{rgb, Color};
use lumo_core::i18n::tr;
use lumo_core::{rect, Rect};
use lumo_platform::taskmgr::{PerfSnapshot, ProcessGroup, ProcessRow, ServiceRow};

pub const W: f32 = 860.0;
pub const H: f32 = 560.0;
pub const SIMPLE_W: f32 = 520.0;
pub const SIMPLE_H: f32 = 480.0;
const RAIL_W: f32 = 166.0;
const TOP_H: f32 = 46.0;
const GROUP_ROW_H: f32 = 36.0;
const CHILD_ROW_H: f32 = 30.0;
const SVC_ROW_H: f32 = 34.0;
const STARTUP_ROW_H: f32 = 48.0;

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let (bw, bh) = if st.tasks_mgr.simple_view { (SIMPLE_W, SIMPLE_H) } else { (W, H) };
    (bw.min(ctx.w - 32.0), bh.min(ctx.h - 80.0))
}

fn format_bps(bps: u64) -> String {
    if bps >= 1_000_000 {
        format!("{:.1} MB/s", bps as f64 / 1_000_000.0)
    } else if bps >= 1_000 {
        format!("{:.0} KB/s", bps as f64 / 1_000.0)
    } else {
        "0 MB/s".into()
    }
}

fn format_mb(b: u64) -> String {
    format!("{:.1} MB", b as f64 / 1_048_576.0)
}

fn format_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3_600;
    let m = (secs % 3_600) / 60;
    if d > 0 {
        format!("{d}d {h}h {m}m")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m {}s", secs % 60)
    }
}

fn has_selection(st: &State) -> bool {
    match st.tasks_mgr.tab {
        TaskTab::Processes => st.tasks_mgr.selected_group.is_some() || st.tasks_mgr.selected_pid.is_some(),
        TaskTab::Details => st.tasks_mgr.selected_pid.is_some(),
        TaskTab::Services => st.tasks_mgr.selected_service.is_some(),
        _ => false,
    }
}

pub fn filtered_groups<'a>(st: &'a State, snap: &'a lumo_platform::taskmgr::TaskMgrSnapshot) -> (Vec<&'a ProcessGroup>, Vec<&'a ProcessGroup>) {
    let q = st.draft(Field::TasksSearch);
    let mut apps: Vec<&ProcessGroup> = Vec::new();
    let mut bg: Vec<&ProcessGroup> = Vec::new();
    for g in &snap.groups {
        if !g.matches(q) {
            continue;
        }
        if g.is_app {
            apps.push(g);
        } else {
            bg.push(g);
        }
    }
    let sort_fn = |a: &&ProcessGroup, b: &&ProcessGroup| {
        let ord = match st.tasks_mgr.sort {
            TaskSort::Name => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
            TaskSort::Cpu => a.cpu_pct.total_cmp(&b.cpu_pct),
            TaskSort::Memory => a.mem_bytes.cmp(&b.mem_bytes),
            TaskSort::Disk => a.disk_bps.cmp(&b.disk_bps),
            TaskSort::Gpu => a.gpu_pct.total_cmp(&b.gpu_pct),
        };
        if st.tasks_mgr.sort_asc { ord } else { ord.reverse() }
    };
    apps.sort_by(sort_fn);
    bg.sort_by(sort_fn);
    (apps, bg)
}

fn filtered_details<'a>(st: &'a State, snap: &'a lumo_platform::taskmgr::TaskMgrSnapshot) -> Vec<&'a ProcessRow> {
    let q = st.draft(Field::TasksSearch).trim().to_ascii_lowercase();
    let mut rows: Vec<&ProcessRow> = snap
        .groups
        .iter()
        .flat_map(|g| g.children.iter())
        .filter(|r| {
            if q.is_empty() {
                return true;
            }
            if let Some(ps) = q.strip_prefix(':') {
                if let Ok(port) = ps.parse::<u16>() {
                    return r.ports.contains(&port);
                }
                return !r.ports.is_empty();
            }
            r.name.to_ascii_lowercase().contains(&q)
                || r.exe.to_ascii_lowercase().contains(&q)
                || r.pid.to_string().contains(&q)
        })
        .collect();
    rows.sort_by(|a, b| {
        let ord = match st.tasks_mgr.sort {
            TaskSort::Name => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
            TaskSort::Cpu => a.cpu_pct.total_cmp(&b.cpu_pct),
            TaskSort::Memory => a.mem_bytes.cmp(&b.mem_bytes),
            TaskSort::Disk => a.disk_bps.cmp(&b.disk_bps),
            TaskSort::Gpu => a.gpu_pct.total_cmp(&b.gpu_pct),
        };
        if st.tasks_mgr.sort_asc { ord } else { ord.reverse() }
    });
    rows
}

fn filtered_services<'a>(st: &'a State, snap: &'a lumo_platform::taskmgr::TaskMgrSnapshot) -> Vec<&'a ServiceRow> {
    let q = st.draft(Field::TasksSearch).trim().to_ascii_lowercase();
    snap.services
        .iter()
        .filter(|s| {
            q.is_empty()
                || s.name.to_ascii_lowercase().contains(&q)
                || s.display.to_ascii_lowercase().contains(&q)
                || s.pid.to_string().contains(&q)
        })
        .collect()
}

pub fn body_height(st: &State) -> f32 {
    let Some(snap) = &st.tasks_mgr.snapshot else { return 200.0 };
    match st.tasks_mgr.tab {
        TaskTab::Processes => {
            let (apps, bg) = filtered_groups(st, snap);
            let mut h = 12.0;
            if !apps.is_empty() {
                h += 28.0;
                for g in apps {
                    h += GROUP_ROW_H;
                    if g.children.len() > 1 && st.tasks_mgr.expanded.contains(&g.key) {
                        h += g.children.len() as f32 * CHILD_ROW_H;
                    }
                }
                h += 8.0;
            }
            if !bg.is_empty() {
                h += 28.0;
                for g in bg {
                    h += GROUP_ROW_H;
                    if g.children.len() > 1 && st.tasks_mgr.expanded.contains(&g.key) {
                        h += g.children.len() as f32 * CHILD_ROW_H;
                    }
                }
            }
            h + 16.0
        }
        TaskTab::Details => filtered_details(st, snap).len() as f32 * CHILD_ROW_H + 24.0,
        TaskTab::Services => filtered_services(st, snap).len() as f32 * SVC_ROW_H + 24.0,
        TaskTab::Startup => st.startup_apps.len().max(1) as f32 * STARTUP_ROW_H + 24.0,
        TaskTab::Performance => 0.0,
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let full = ui.p.area();
    ui.out.entrance = Some(Entrance::card(0));

    let mut content = full;
    if !st.tasks_mgr.simple_view {
        let rail = content.cut_left(RAIL_W);
        ui.p.fill(rect(rail.right(), full.y, 1.0, full.h), 0.0, c.line);
        draw_rail(ui, rail);
    }

    // Top bar: Search pill + coral-red End task + Simple view toggle + Close button.
    let mut top = content.cut_top(TOP_H).inset(14.0, 8.0);
    ui.p.fill(rect(content.x, top.bottom() + 7.0, content.w, 1.0), 0.0, c.line);

    let close_r = top.cut_right(28.0).center(26.0, 26.0);
    ui.p.circle(close_r.cx(), close_r.cy(), 13.0, c.card);
    ui.p.icon(g::CLOSE, close_r, 12.5, c.dim);
    ui.spot(close_r, tr("Close"), 13.0, Act::Close).tip = Some(tr("Close").into());
    top.cut_right(6.0);

    let simple_r = top.cut_right(28.0).center(26.0, 26.0);
    ui.p.circle(simple_r.cx(), simple_r.cy(), 13.0, if st.tasks_mgr.simple_view { c.raised } else { c.card });
    ui.p.icon(if st.tasks_mgr.simple_view { g::WINDOW } else { g::APPS }, simple_r, 13.0, c.dim);
    ui.spot(simple_r, tr("Simple view"), 13.0, Act::TasksToggleSimple).tip = Some(tr("Simple view").into());
    top.cut_right(10.0);

    let end_on = has_selection(st);
    let end_lbl = tr("End task");
    let end_w = (ui.p.measure(end_lbl, 11.8, 700).ceil() + 48.0).max(100.0);
    let end_r = top.cut_right(end_w).center(end_w, 28.0);
    let end_bg = if end_on { rgb(0xE11D48) } else { c.card };
    let end_fg = if end_on { rgb(0xFFFFFF) } else { c.faint };
    ui.p.fill(end_r, 14.0, end_bg);
    if !end_on {
        ui.p.stroke(end_r, 14.0, 1.0, c.line);
    }
    let mut ei = end_r.inset(10.0, 0.0);
    ui.p.icon(g::CLOSE, ei.cut_left(13.0), 11.0, end_fg);
    ei.cut_left(4.0);
    ui.text(end_lbl, ei, 11.8, 700, end_fg);
    if end_on {
        ui.spot(end_r, end_lbl, 14.0, Act::TasksEndSelected);
    }
    top.cut_right(10.0);

    let search_r = top.cut_left((top.w).min(280.0));
    ui.field(search_r, Field::TasksSearch, tr("Name, :port, file"), Some(g::SEARCH), 12.2);

    let mut body_area = content.inset(12.0, 8.0);
    match st.tasks_mgr.tab {
        TaskTab::Processes => draw_process_headers(ui, body_area.cut_top(42.0)),
        TaskTab::Details => draw_detail_headers(ui, body_area.cut_top(30.0)),
        TaskTab::Services => draw_service_headers(ui, body_area.cut_top(30.0)),
        TaskTab::Performance | TaskTab::Startup => {}
    }
    // Always mount `ui.out.body` on ALL 5 tabs so switching tabs plays the GPU morph/swipe transition
    // with ZERO full-window reload while the rail, gliding pill, search bar, and End task stay rock solid!
    ui.out.body = Some((body_area, body_height(st).max(body_area.h)));

    // Floating right-click obsidian action menu (matching Image 2 panel 4!)
    if let Some(menu) = st.tasks_mgr.ctx_menu.clone() {
        draw_ctx_menu(ui, full, &menu);
    }
}

fn draw_rail(ui: &mut Ui, rail: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut a = rail.inset(12.0, 14.0);
    ui.enter_heading("tasks:hdr:title", tr("Tasks"), a.cut_top(30.0), 19.0, 800, c.text, Align::Left);
    a.cut_top(12.0);

    let nav: [(TaskTab, char, &str); 5] = [
        (TaskTab::Processes, g::LIST_CHECK, tr("Processes")),
        (TaskTab::Performance, g::ACTIVITY, tr("Performance")),
        (TaskTab::Startup, g::POWER, tr("Startup")),
        (TaskTab::Details, g::FILE, tr("Details")),
        (TaskTab::Services, g::SETTINGS, tr("Services")),
    ];
    for (tab, icon, label) in nav {
        let row = a.cut_top(34.0);
        a.cut_top(3.0);
        let on = st.tasks_mgr.tab == tab;
        if on {
            ui.tab_pill(0x7A5C_0001, row, 10.0, c.raised);
        }
        let mut inner = row.inset(10.0, 0.0);
        let fg = if on { c.text } else { c.dim };
        ui.p.icon(icon, inner.cut_left(18.0), 14.5, fg);
        inner.cut_left(8.0);
        ui.text(&fit_line(ui, label, inner.w, 12.6, if on { 700 } else { 500 }), inner, 12.6, if on { 700 } else { 500 }, fg);
        ui.spot(row, label, 10.0, Act::TasksOpenTab(tab)).role = Role::Radio(on);
    }

    // Bottom 3 rail actions
    let mut bot = a.cut_bottom(98.0);
    let items: [(char, &str, bool, Act); 3] = [
        (g::SHIELD, tr("Run as admin"), false, Act::TasksRunAsAdmin),
        (g::APPS, tr("Simple view"), st.tasks_mgr.simple_view, Act::TasksToggleSimple),
        (g::PIN, tr("Always on top"), st.tasks_mgr.always_on_top, Act::TasksToggleOnTop),
    ];
    for (icon, label, on, act) in items {
        let row = bot.cut_top(30.0);
        bot.cut_top(2.0);
        if on {
            ui.p.fill(row, 8.0, c.card);
        }
        let mut inner = row.inset(8.0, 0.0);
        let fg = if on { c.accent } else { c.dim };
        ui.p.icon(icon, inner.cut_left(16.0), 13.0, fg);
        inner.cut_left(7.0);
        ui.text(&fit_line(ui, label, inner.w, 11.4, if on { 600 } else { 500 }), inner, 11.4, if on { 600 } else { 500 }, fg);
        ui.spot(row, label, 8.0, act);
    }
}

fn draw_process_headers(ui: &mut Ui, mut r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let (cpu_t, mem_t, disk_t, gpu_t) = match &st.tasks_mgr.snapshot {
        Some(s) => (
            format!("{:.0}%", s.perf.cpu_pct),
            format!("{:.0}%", s.perf.mem_pct),
            format!("{:.0}%", s.perf.disk_pct),
            format!("{:.0}%", s.perf.gpu_pct),
        ),
        None => ("—".into(), "—".into(), "—".into(), "—".into()),
    };
    let cols: [(TaskSort, f32, &str, String); 4] = [
        (TaskSort::Gpu, 60.0, tr("GPU"), gpu_t),
        (TaskSort::Disk, 78.0, tr("Disk"), disk_t),
        (TaskSort::Memory, 88.0, tr("Memory"), mem_t),
        (TaskSort::Cpu, 68.0, tr("CPU"), cpu_t),
    ];
    for (sort, cw, label, big) in cols {
        let cell = r.cut_right(cw);
        let active = st.tasks_mgr.sort == sort;
        let caret = if active { if st.tasks_mgr.sort_asc { "▲ " } else { "▼ " } } else { "" };
        ui.right(&big, rect(cell.x, cell.y + 1.0, cell.w - 4.0, 22.0), 15.0, 700, c.text);
        ui.right(&format!("{caret}{label}"), rect(cell.x, cell.y + 22.0, cell.w - 4.0, 16.0), 10.6, if active { 700 } else { 500 }, if active { c.accent } else { c.dim });
        ui.spot(cell, label, 6.0, Act::TasksSortBy(sort));
    }
    let active_n = st.tasks_mgr.sort == TaskSort::Name;
    ui.text(tr("Name"), rect(r.x + 8.0, r.y + 20.0, r.w - 12.0, 18.0), 11.4, if active_n { 700 } else { 500 }, if active_n { c.accent } else { c.dim });
    ui.spot(r, tr("Name"), 6.0, Act::TasksSortBy(TaskSort::Name));
    ui.p.fill(rect(r.x, r.bottom() - 1.0, r.w + 294.0, 1.0), 0.0, c.line);
}

fn draw_detail_headers(ui: &mut Ui, mut r: Rect) {
    let c = ui.c;
    ui.right(tr("Memory"), r.cut_right(92.0), 11.2, 600, c.dim);
    ui.right(tr("CPU"), r.cut_right(68.0), 11.2, 600, c.dim);
    ui.right(tr("Status"), r.cut_right(84.0), 11.2, 600, c.dim);
    ui.right("PID", r.cut_right(68.0), 11.2, 600, c.dim);
    ui.text(tr("Name"), rect(r.x + 8.0, r.y, r.w - 8.0, r.h), 11.2, 600, c.dim);
    ui.p.fill(rect(r.x, r.bottom() - 1.0, r.w + 312.0, 1.0), 0.0, c.line);
}

fn draw_service_headers(ui: &mut Ui, mut r: Rect) {
    let c = ui.c;
    ui.right(tr("Status"), r.cut_right(104.0), 11.2, 600, c.dim);
    ui.right("PID", r.cut_right(68.0), 11.2, 600, c.dim);
    ui.text(tr("Name"), r.cut_left(180.0).inset(6.0, 0.0), 11.2, 600, c.dim);
    ui.text(tr("Description"), r.inset(6.0, 0.0), 11.2, 600, c.dim);
    ui.p.fill(rect(r.x, r.bottom() - 1.0, r.w + 172.0, 1.0), 0.0, c.line);
}

pub fn body(ui: &mut Ui) {
    let st = ui.st;
    match st.tasks_mgr.tab {
        TaskTab::Processes => body_processes(ui),
        TaskTab::Startup => body_startup(ui),
        TaskTab::Details => body_details(ui),
        TaskTab::Services => body_services(ui),
        TaskTab::Performance => {
            let a = ui.p.area();
            if let Some(snap) = &st.tasks_mgr.snapshot {
                draw_performance(ui, a, &snap.perf);
            } else {
                ui.empty(a, g::ACTIVITY, tr("Loading…"), "");
            }
        }
    }
}

fn is_system_daemon(exe: &str) -> bool {
    let low = exe.to_ascii_lowercase();
    if !low.contains("\\windows\\system32\\") && !low.contains("\\windows\\syswow64\\") {
        return false;
    }
    low.ends_with("svchost.exe")
        || low.ends_with("conhost.exe")
        || low.ends_with("dllhost.exe")
        || low.ends_with("csrss.exe")
        || low.ends_with("runtimebroker.exe")
        || low.ends_with("sihost.exe")
        || low.ends_with("taskhostw.exe")
        || low.ends_with("lsass.exe")
        || low.ends_with("wininit.exe")
        || low.ends_with("services.exe")
        || low.ends_with("dwm.exe")
        || low.ends_with("fontdrvhost.exe")
}

fn body_processes(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let Some(snap) = &st.tasks_mgr.snapshot else {
        ui.empty(a, g::ACTIVITY, tr("Loading…"), "");
        return;
    };
    let (apps, bg) = filtered_groups(st, snap);
    if apps.is_empty() && bg.is_empty() {
        ui.empty(a, g::SEARCH, tr("No matches"), "");
        return;
    }

    for (title, list) in [(tr("Apps"), apps), (tr("Background"), bg)] {
        if list.is_empty() {
            continue;
        }
        let hdr = a.cut_top(26.0);
        if ui.p.sees(hdr) {
            let lbl = format!("{title}  {}", list.len());
            ui.text(&lbl, hdr.inset(8.0, 0.0), 11.6, 700, c.dim);
        }
        for g in list {
            let row = a.cut_top(GROUP_ROW_H);
            let exp = g.children.len() > 1 && st.tasks_mgr.expanded.contains(&g.key);
            if ui.p.sees(row) {
                let sel = st.tasks_mgr.selected_group.as_deref() == Some(g.key.as_str());
                if sel {
                    ui.p.fill(row, 8.0, c.raised);
                } else if g.cpu_pct >= 18.0 {
                    ui.p.fill(row, 8.0, c.warn.alpha(0.08));
                }
                let mut r = rect(row.x, row.y, row.w - 4.0, row.h);
                ui.right(&format!("{:.0}%", g.gpu_pct), r.cut_right(60.0), 11.8, 500, c.faint);
                ui.right(&format_bps(g.disk_bps), r.cut_right(78.0), 11.6, 500, if g.disk_bps > 100_000 { c.text } else { c.faint });
                ui.right(&format_mb(g.mem_bytes), r.cut_right(88.0), 11.8, 600, c.text);
                ui.right(&format!("{:.1}%", g.cpu_pct), r.cut_right(68.0), 11.8, 600, if g.cpu_pct >= 15.0 { c.warn } else { c.dim });

                let chev = r.cut_left(20.0);
                if g.children.len() > 1 {
                    ui.p.icon(if exp { g::DOWN } else { g::RIGHT }, chev, 11.5, c.faint);
                    ui.spot(chev, &g.name, 6.0, Act::TasksToggleGroup(g.key.clone()));
                }
                let icon_r = r.cut_left(26.0).center(20.0, 20.0);
                let fetch_icon = g.is_app || !is_system_daemon(&g.exe);
                if fetch_icon {
                    if let Some(bmp) = (!g.icon_key.is_empty()).then(|| st.icon(&g.icon_key)).flatten() {
                        ui.p.image_fit(&bmp, icon_r, 1.0);
                    } else {
                        ui.p.icon(g::APPS, icon_r, 15.0, c.faint);
                    }
                } else {
                    ui.p.icon(g::SETTINGS, icon_r, 13.5, c.faint);
                }
                r.cut_left(6.0);
                let title_s = if g.children.len() > 1 { format!("{}  {}", g.name, g.children.len()) } else { g.name.clone() };
                ui.text(&fit_line(ui, &title_s, r.w - 6.0, 12.6, 600), r, 12.6, 600, c.text);

                let primary_pid = g.children.first().map_or(0, |ch| ch.pid);
                let eff = g.children.first().is_some_and(|ch| ch.efficiency);
                let ctx = TaskCtxMenu {
                    x: row.cx(),
                    y: row.bottom(),
                    target: TaskCtxTarget::Group {
                        key: g.key.clone(),
                        name: g.name.clone(),
                        exe: g.exe.clone(),
                        pids: g.pids.clone(),
                        primary_pid,
                        efficiency: eff,
                    },
                };
                let sp = ui.spot(rect(row.x + 20.0, row.y, (row.w - 20.0).max(20.0), row.h), &g.name, 8.0, Act::TasksSelectGroup(g.key.clone()));
                sp.alt = Act::TasksCtxMenu(Some(ctx));
            }

            if exp {
                for ch in &g.children {
                    let crow = a.cut_top(CHILD_ROW_H);
                    if !ui.p.sees(crow) {
                        continue;
                    }
                    let csel = st.tasks_mgr.selected_pid == Some(ch.pid);
                    if csel {
                        ui.p.fill(crow, 7.0, c.raised);
                    }
                    let mut cr = rect(crow.x, crow.y, crow.w - 4.0, crow.h);
                    ui.right(&format!("{:.0}%", ch.gpu_pct), cr.cut_right(60.0), 11.0, 500, c.faint);
                    ui.right(&format_bps(ch.disk_bps), cr.cut_right(78.0), 11.0, 500, c.faint);
                    ui.right(&format_mb(ch.mem_bytes), cr.cut_right(88.0), 11.2, 500, c.dim);
                    ui.right(&format!("{:.1}%", ch.cpu_pct), cr.cut_right(68.0), 11.2, 500, c.dim);
                    cr.cut_left(38.0);
                    let ir = cr.cut_left(20.0).center(15.0, 15.0);
                    if g.is_app || !is_system_daemon(&ch.exe) {
                        if let Some(bmp) = (!ch.icon_key.is_empty()).then(|| st.icon(&ch.icon_key)).flatten() {
                            ui.p.image_fit(&bmp, ir, 0.85);
                        }
                    }
                    cr.cut_left(6.0);
                    let lbl = format!("{}  {}", ch.name, ch.pid);
                    ui.text(&fit_line(ui, &lbl, cr.w - 6.0, 11.6, 500), cr, 11.6, 500, c.dim);
                    let cctx = TaskCtxMenu {
                        x: crow.cx(),
                        y: crow.bottom(),
                        target: TaskCtxTarget::Process { pid: ch.pid, name: ch.name.clone(), exe: ch.exe.clone(), efficiency: ch.efficiency },
                    };
                    let sp = ui.spot(crow, &lbl, 7.0, Act::TasksSelectPid(ch.pid));
                    sp.alt = Act::TasksCtxMenu(Some(cctx));
                }
            }
        }
        a.cut_top(8.0);
    }
}

fn draw_performance(ui: &mut Ui, mut a: Rect, perf: &PerfSnapshot) {
    let (st, c) = (ui.st, ui.c);
    let mut left = a.cut_left(174.0);
    a.cut_left(14.0);

    let kinds: [(PerfKind, &str, String, &[f32], Color); 5] = [
        (PerfKind::Cpu, tr("CPU"), format!("{:.0}%", perf.cpu_pct), &perf.cpu_hist, c.text),
        (PerfKind::Memory, tr("Memory"), format!("{:.0}%", perf.mem_pct), &perf.mem_hist, c.accent),
        (PerfKind::Disk, tr("Disk"), format!("{:.0}%", perf.disk_pct), &perf.disk_hist, c.good),
        (PerfKind::Network, tr("Network"), format!("{:.0}%", perf.net_pct), &perf.net_hist, rgb(0xA855F7)),
        (PerfKind::Gpu, tr("GPU"), format!("{:.0}%", perf.gpu_pct), &perf.gpu_hist, c.warn),
    ];
    for (k, lbl, val, hist, col) in kinds {
        let card = left.cut_top(74.0);
        left.cut_top(8.0);
        let on = st.tasks_mgr.perf_kind == k;
        ui.p.fill(card, 12.0, if on { c.raised } else { c.card });
        ui.p.stroke(card, 12.0, 1.0, if on { c.accent.alpha(0.55) } else { c.line });
        let mut inner = card.inset(10.0, 7.0);
        let mut top = inner.cut_top(20.0);
        ui.right(&val, top.cut_right(46.0), 12.8, 700, c.text);
        ui.text(lbl, top, 12.2, 600, c.dim);
        inner.cut_top(4.0);
        ui.p.chart(inner, hist, 1.8, col, true);
        ui.spot(card, lbl, 12.0, Act::TasksSelectPerf(k));
    }

    let (title, sub, big, hist, col) = match st.tasks_mgr.perf_kind {
        PerfKind::Cpu => (tr("CPU"), perf.cpu_name.as_str(), format!("{:.0}%", perf.cpu_pct), &perf.cpu_hist, c.text),
        PerfKind::Memory => (tr("Memory"), "RAM", format!("{:.0}%", perf.mem_pct), &perf.mem_hist, c.accent),
        PerfKind::Disk => (tr("Disk"), "IO", format!("{:.0}%", perf.disk_pct), &perf.disk_hist, c.good),
        PerfKind::Network => (tr("Network"), "Ethernet / Wi-Fi", format!("{:.0}%", perf.net_pct), &perf.net_hist, rgb(0xA855F7)),
        PerfKind::Gpu => (tr("GPU"), perf.gpu_name.as_str(), format!("{:.0}%", perf.gpu_pct), &perf.gpu_hist, c.warn),
    };

    let mut hdr = a.cut_top(48.0);
    ui.right(&big, hdr.cut_right(96.0), 28.0, 800, c.text);
    ui.text(title, hdr.cut_top(24.0), 18.0, 800, c.text);
    ui.text(&fit_line(ui, sub, hdr.w, 11.8, 500), hdr, 11.8, 500, c.dim);
    a.cut_top(10.0);

    let chart_card = a.cut_top(178.0);
    ui.card(chart_card);
    ui.p.chart(chart_card.inset(14.0, 14.0), hist, 2.2, col, true);
    let mut axis = a.cut_top(20.0);
    ui.right(tr("Now"), axis.cut_right(60.0), 10.6, 500, c.faint);
    ui.text(tr("60 seconds"), axis, 10.6, 500, c.faint);
    a.cut_top(12.0);

    // Compact live telemetry stats grid
    let row1 = a.cut_top(44.0).columns(3, 10.0);
    for (mut cell, (k, v)) in row1.into_iter().zip([
        (tr("Processes"), perf.processes.to_string()),
        (tr("Threads"), perf.threads.to_string()),
        (tr("Handles"), perf.handles.to_string()),
    ]) {
        ui.text(k, cell.cut_top(16.0), 11.2, 500, c.dim);
        ui.text(&v, cell, 16.0, 700, c.text);
    }
    a.cut_top(8.0);
    let row2 = a.cut_top(44.0).columns(3, 10.0);
    let mem_stat = format!("{} / {}", bytes(perf.mem_used), bytes(perf.mem_total));
    for (mut cell, (k, v)) in row2.into_iter().zip([
        (tr("Uptime"), format_uptime(perf.uptime_secs)),
        (tr("Cores"), format!("{} / {}", perf.cores, perf.logical)),
        (tr("Memory"), mem_stat),
    ]) {
        ui.text(k, cell.cut_top(16.0), 11.2, 500, c.dim);
        ui.text(&fit_line(ui, &v, cell.w, 14.2, 700), cell, 14.2, 700, c.text);
    }

    if a.h >= 66.0 && !perf.top_consumers.is_empty() {
        a.cut_top(14.0);
        ui.text(tr("Top consumers"), a.cut_top(20.0), 11.2, 600, c.dim);
        a.cut_top(6.0);
        let chips = a.cut_top(38.0).columns(4, 8.0);
        for (chip, (name, ik, cpu)) in chips.into_iter().zip(perf.top_consumers.iter()) {
            ui.p.fill(chip, 10.0, c.card);
            let mut inner = chip.inset(8.0, 4.0);
            let ir = inner.cut_left(22.0).center(18.0, 18.0);
            if let Some(bmp) = (!ik.is_empty()).then(|| st.icon(ik)).flatten() {
                ui.p.image_fit(&bmp, ir, 1.0);
            } else {
                ui.p.icon(g::APPS, ir, 14.0, c.faint);
            }
            inner.cut_left(6.0);
            ui.text(&fit_line(ui, name, inner.w, 10.8, 600), inner.cut_top(14.0), 10.8, 600, c.text);
            ui.text(&format!("{cpu:.1}%"), inner, 10.4, 500, c.dim);
        }
    }
}

fn body_startup(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    if st.startup_apps.is_empty() {
        ui.empty(a, g::POWER, tr("No startup apps"), "");
        return;
    }
    for app in &st.startup_apps {
        let row = a.cut_top(STARTUP_ROW_H);
        if !ui.p.sees(row) {
            continue;
        }
        let mut r = row.inset(8.0, 6.0);
        let tog = r.cut_right(42.0).center(40.0, 22.0);
        ui.p.toggle_switch(tog, app.enabled, &c, true);
        ui.spot(tog, &app.name, 11.0, Act::ToggleStartup(app.id.clone())).role = Role::Toggle(app.enabled);
        r.cut_right(10.0);
        let ir = r.cut_left(30.0).center(24.0, 24.0);
        if let Some(bmp) = st.icon(&app.icon_key) {
            ui.p.image_fit(&bmp, ir, 1.0);
        } else {
            ui.p.icon(g::APPS, ir, 16.0, c.faint);
        }
        r.cut_left(8.0);
        ui.text(&fit_line(ui, &app.name, r.w, 12.6, 600), r.cut_top(19.0), 12.6, 600, c.text);
        ui.text(&fit_line(ui, &app.exe, r.w, 10.8, 500), r, 10.8, 500, c.dim);
    }
}

fn body_details(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let Some(snap) = &st.tasks_mgr.snapshot else { return };
    for ch in filtered_details(st, snap) {
        let row = a.cut_top(CHILD_ROW_H);
        if !ui.p.sees(row) {
            continue;
        }
        let sel = st.tasks_mgr.selected_pid == Some(ch.pid);
        if sel {
            ui.p.fill(row, 7.0, c.raised);
        }
        let mut r = row;
        ui.right(&format_mb(ch.mem_bytes), r.cut_right(92.0), 11.4, 500, c.text);
        ui.right(&format!("{:.1}%", ch.cpu_pct), r.cut_right(68.0), 11.4, 500, c.dim);
        ui.right(ch.status, r.cut_right(84.0), 11.2, 500, if ch.efficiency { c.good } else { c.dim });
        ui.right(&ch.pid.to_string(), r.cut_right(68.0), 11.2, 500, c.faint);
        ui.text(&fit_line(ui, &ch.name, r.w - 8.0, 11.8, 600), r.inset(8.0, 0.0), 11.8, 600, c.text);
        let ctx = TaskCtxMenu {
            x: row.cx(),
            y: row.bottom(),
            target: TaskCtxTarget::Process { pid: ch.pid, name: ch.name.clone(), exe: ch.exe.clone(), efficiency: ch.efficiency },
        };
        let sp = ui.spot(row, &ch.name, 7.0, Act::TasksSelectPid(ch.pid));
        sp.alt = Act::TasksCtxMenu(Some(ctx));
    }
}

fn body_services(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let Some(snap) = &st.tasks_mgr.snapshot else { return };
    for s in filtered_services(st, snap) {
        let row = a.cut_top(SVC_ROW_H);
        if !ui.p.sees(row) {
            continue;
        }
        let sel = st.tasks_mgr.selected_service.as_deref() == Some(s.name.as_str());
        if sel {
            ui.p.fill(row, 7.0, c.raised);
        }
        let mut r = row;
        let st_cell = r.cut_right(104.0);
        let st_lbl = if s.running { tr("Running") } else { tr("Stopped") };
        let st_col = if s.running { c.good } else { c.faint };
        let dot_x = st_cell.right() - ui.p.measure(st_lbl, 11.2, 600) - 14.0;
        ui.p.circle(dot_x.max(st_cell.x + 8.0), st_cell.cy(), 3.2, st_col);
        ui.right(st_lbl, st_cell.inset(6.0, 0.0), 11.2, 600, st_col);
        let pid_s = if s.pid > 0 { s.pid.to_string() } else { String::new() };
        ui.right(&pid_s, r.cut_right(68.0), 11.2, 500, c.faint);
        ui.text(&fit_line(ui, &s.name, 170.0, 12.0, 600), r.cut_left(180.0).inset(6.0, 0.0), 12.0, 600, c.text);
        ui.text(&fit_line(ui, &s.display, r.w - 10.0, 11.6, 500), r.inset(6.0, 0.0), 11.6, 500, c.dim);
        let ctx = TaskCtxMenu {
            x: row.cx(),
            y: row.bottom(),
            target: TaskCtxTarget::Service { name: s.name.clone(), running: s.running },
        };
        let sp = ui.spot(row, &s.name, 7.0, Act::TasksSelectService(s.name.clone()));
        sp.alt = Act::TasksCtxMenu(Some(ctx));
    }
}

fn draw_ctx_menu(ui: &mut Ui, bounds: Rect, menu: &TaskCtxMenu) {
    let c = ui.c;
    // Backdrop dismiss click
    ui.spot(bounds, "", 0.0, Act::TasksCtxMenu(None)).glow = None;
    let items: Vec<(String, Act, bool)> = match &menu.target {
        TaskCtxTarget::Group { name, exe, pids, primary_pid, efficiency, .. } => vec![
            (tr("End task").into(), Act::TasksEndPid(*primary_pid), true),
            (tr("End process tree").into(), Act::TasksEndTree(pids.clone()), true),
            (if *efficiency { format!("✓ {}", tr("Efficiency mode")) } else { tr("Efficiency mode").into() }, Act::TasksToggleEfficiency(*primary_pid), false),
            (tr("Priority").into(), Act::TasksCyclePriority(*primary_pid), false),
            (tr("Open file location").into(), Act::TasksOpenLocation(exe.clone()), false),
            (tr("Search online").into(), Act::TasksSearchOnline(name.clone()), false),
            (tr("View details").into(), Act::TasksOpenTab(TaskTab::Details), false),
            (tr("Copy path").into(), Act::TasksCopyPath(exe.clone()), false),
        ],
        TaskCtxTarget::Process { pid, name, exe, efficiency } => vec![
            (tr("End task").into(), Act::TasksEndPid(*pid), true),
            (if *efficiency { format!("✓ {}", tr("Efficiency mode")) } else { tr("Efficiency mode").into() }, Act::TasksToggleEfficiency(*pid), false),
            (tr("Priority").into(), Act::TasksCyclePriority(*pid), false),
            (tr("Open file location").into(), Act::TasksOpenLocation(exe.clone()), false),
            (tr("Search online").into(), Act::TasksSearchOnline(name.clone()), false),
            (tr("Copy path").into(), Act::TasksCopyPath(exe.clone()), false),
        ],
        TaskCtxTarget::Service { name, running } => {
            if *running {
                vec![
                    (tr("Stop").into(), Act::TasksServiceAction(name.clone(), ServiceOp::Stop), true),
                    (tr("Restart").into(), Act::TasksServiceAction(name.clone(), ServiceOp::Restart), false),
                ]
            } else {
                vec![(tr("Start").into(), Act::TasksServiceAction(name.clone(), ServiceOp::Start), false)]
            }
        }
    };
    let mw = 212.0;
    let mh = items.len() as f32 * 32.0 + 12.0;
    let mx = menu.x.clamp(bounds.x + 8.0, (bounds.right() - mw - 8.0).max(bounds.x + 8.0));
    let my = menu.y.clamp(bounds.y + 8.0, (bounds.bottom() - mh - 8.0).max(bounds.y + 8.0));
    let mr = rect(mx, my, mw, mh);
    ui.p.fill(mr, 12.0, c.solid);
    ui.p.stroke(mr, 12.0, 1.0, c.line);
    let mut inner = mr.inset(6.0, 6.0);
    for (label, act, danger) in items {
        let r = inner.cut_top(30.0);
        inner.cut_top(2.0);
        if danger {
            ui.p.fill(r, 8.0, rgb(0xE11D48).alpha(0.92));
            ui.text(&label, r.inset(10.0, 0.0), 12.0, 700, rgb(0xFFFFFF));
        } else {
            ui.text(&label, r.inset(10.0, 0.0), 12.0, 500, c.text);
        }
        ui.spot(r, &label, 8.0, act);
    }
}
