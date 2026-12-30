//! Print what the modules see. `cargo run -p smooth-platform --example probe -- wins apps`
use smooth_platform::*;
use std::time::Instant;
fn show<T: std::fmt::Debug>(what: &'static str) -> Post<T> {
    std::sync::Arc::new(move |v| println!("{what}: {v:?}"))
}
fn wait(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}
fn main() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    for a in std::env::args().skip(1) {
        let t = Instant::now();
        println!("== {a}");
        match a.as_str() {
            "sys" => {
                println!("{:?}", util::system_look());
                for m in util::monitors() {
                    println!("{m:?}");
                }
                println!("local-utc {} idle {} name set: {}", util::local_now() - util::now(), util::idle_seconds(), !util::user_name().is_empty());
            }
            "wins" => {
                let l = wins::Lister::default();
                for w in l.list() {
                    println!("{} [{}] {} min={} full={:?}", w.title.chars().take(24).collect::<String>(), w.aumid, w.exe, w.minimized, wins::fullscreen(w.hwnd));
                }
                let t = Instant::now();
                l.list();
                println!("second listing {:?}", t.elapsed());
            }
            "apps" => {
                let v = apps::installed();
                println!("{} apps, {:?}", v.len(), t.elapsed());
                for a in v.iter().step_by((v.len() / 12).max(1)) {
                    println!("{a:?}");
                }
                for a in v.iter().filter(|a| std::env::args().skip(2).any(|n| a.name.to_lowercase().contains(&n.to_lowercase()) || a.target.to_lowercase().contains(&n.to_lowercase()))) {
                    println!("asked for {a:?}");
                }
                println!("games: {:?}", apps::steam().iter().map(|a| &a.name).collect::<Vec<_>>());
                println!("snipping_tool_id: {:?}", apps::snipping_tool_id());
                println!("default_browser_id: {:?}", apps::default_browser_id(&v));
                println!("pins: {:#?}", apps::taskbar_pins());
                println!("recent: {}", apps::recent(8).len());
            }
            "icons" => {
                let all = apps::installed();
                let games = apps::steam();
                let total = all.len() + games.len();
                let mut ok = 0usize;
                let mut missing = Vec::new();
                for a in all.iter().chain(games.iter()) {
                    match apps::icon_for_app(&a.id, 64) {
                        Some(_) => ok += 1,
                        None => missing.push((a.name.clone(), a.id.clone())),
                    }
                }
                println!("resolved {ok}/{total} ({:.1}%) in {:?}", ok as f64 * 100.0 / total.max(1) as f64, t.elapsed());
                for (name, id) in &missing {
                    println!("  MISSING: {name} [{id}]");
                }
            }
            "weather" => {
                let detected = weather::detect_town();
                println!("detected town: {detected:?}");
                if let Some(town) = detected {
                    let cur = weather::fetch(&town);
                    println!("live weather: {:?}", cur.map(|w| (w.town, w.temp_c, w.condition, w.full.days.len())));
                }
            }
            "audio" => {
                let tx = audio::start(show("sound"));
                let _ = tx.send(audio::Cmd::Watch(true));
                audio::listen(String::new(), show("levels"));
                wait(700);
                audio::stop_listening();
            }
            "media" => {
                let _tx = media::start(show("track"), show("players"));
                wait(900);
            }
            "net" => {
                let tx = net::start(show("net"));
                let _ = tx.send(net::Cmd::Scan);
                let _ = tx.send(net::Cmd::Devices);
                wait(4000);
            }
            "power" => {
                println!("{:?} {:?}", power::battery(), power::mode());
                println!("{:?}", power::plans());
                let tx = power::brightness(show("screens"));
                let _ = tx.send(power::Cmd::Refresh);
                wait(2500);
            }
            "stats" => {
                let mut s = stats::Sampler::default();
                s.sample(true, true);
                s.top(5, false);
                wait(500);
                let t = Instant::now();
                println!("{:?} in {:?}", s.sample(true, true), t.elapsed());
                let t = Instant::now();
                println!("{:#?} in {:?}", s.top(4, false), t.elapsed());
            }
            "clip" => println!(
                "{}",
                match clipboard::read(0) {
                    Some(clipboard::Clip::Text(t)) => format!("text, {} characters", t.chars().count()),
                    Some(clipboard::Clip::Files(f)) => format!("{} files", f.len()),
                    Some(clipboard::Clip::Image(p)) => format!("{p:?}"),
                    Some(clipboard::Clip::Png(b)) => format!("PNG, {} bytes", b.len()),
                    None => "nothing".into(),
                }
            ),
            "notes" => {
                let _tx = notify::start(std::sync::Arc::new(|e| match e {
                    notify::Event::Denied => println!("denied"),
                    notify::Event::All(v, new) => println!("{} notes from {:?}, new {new:?}", v.len(), v.iter().map(|n| &n.app).collect::<Vec<_>>()),
                }));
                wait(2500);
            }
            "files" => {
                for q in ["smooth", "zdj", "pdf"] {
                    let t = Instant::now();
                    let r = files::search(q, 8);
                    println!("{q}: {:?} in {:?}", r.map(|v| v.len()), t.elapsed());
                    let t = Instant::now();
                    println!("  elsewhere: {} in {:?}", files::elsewhere(q, 8).len(), t.elapsed());
                }
            }
            "tidy" => util::give_back(),
            // Time to look at the process from outside.
            "pause" => wait(4000),
            "tray" => {
                let (tx, rx) = std::sync::mpsc::channel();
                tray::start(std::sync::Arc::new(move |e| {
                    let _ = tx.send(e);
                }));
                wait(3000);
                tray::stop();
                let last = rx.try_iter().filter_map(|e| if let tray::Event::Icons(v) = e { Some(v) } else { None }).last().unwrap_or_default();
                for i in last {
                    let exe = util::process_path(tray::owner_pid(&i)).unwrap_or_default();
                    println!("{} uid={} hidden={} of windows={} picture={}", exe.rsplit('\\').next().unwrap_or(""), i.uid, i.hidden, i.of_windows(), i.image.is_some());
                }
            }
            "wall" => {
                let p = wallpaper::current(100, 100);
                if let wallpaper::Picture::File(f) = &p {
                    println!("{f}");
                }
                let mut x = wallpaper::pixels(&p, 320, 180);
                println!("accent {:?}", smooth_core::color::accent(&x.rgba()).map(|c| c.hex()));
                x.blur(8);
                println!("{} choices", wallpaper::choices(60).len());
            }
            "web" => println!("{:?}", web::get("https://api.open-meteo.com/v1/forecast?latitude=52&longitude=21&current=temperature_2m").map(|t| t.len())),
            "startup" => {
                for s in startup::list() {
                    let has_ico = startup::icon(&s, 64).is_some();
                    println!("{} [{}] enabled={} writable={} icon={} key={}", s.name, s.id, s.enabled, s.writable, has_ico, s.icon_key);
                }
            }
            "memory" => {
                let list = stats::memory_apps(40);
                println!("{} memory apps:", list.len());
                for m in list.iter().take(15) {
                    let has_ico = apps::icon(&m.icon_key, 64).is_some();
                    println!("{} ({} MB) close={} icon={} key={}", m.name, m.memory_mb, m.can_close, has_ico, m.icon_key);
                }
            }
            "disk" => {
                let s = disk::disk_summary();
                println!("total={} GB free={} GB reclaimable={} MB", s.total_bytes >> 30, s.free_bytes >> 30, s.reclaimable_bytes >> 20);
                for c in &s.categories {
                    println!("  {:?}: {} MB ({} files)", c.kind, c.bytes >> 20, c.file_count);
                }
            }
            "spaces" => {
                let open = wins::snapshot_open_apps(None);
                println!("{} open windows:", open.len());
                for w in &open {
                    println!("{} [{}] {} bounds={:?}", w.title.chars().take(24).collect::<String>(), w.aumid, w.exe, w.bounds);
                }
            }
            "privacy" => {
                privacy::watch(show("in use"));
                wait(200);
            }
            "agents" => {
                let st = agents::poll_status();
                println!("any_working={} plans={}", st.any_working, st.plans.len());
                for a in &st.agents {
                    println!("  {} installed={} running={} working={} active={} plan={}", a.name, a.installed, a.running, a.working, a.active_count, a.plan.is_some());
                }
            }
            _ => println!("unknown"),
        }
        println!("   {:?}", t.elapsed());
    }
}
