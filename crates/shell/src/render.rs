//! Draws any view into a file, without touching the screen: `lumo --render home out.png`.
//! Used to look at the interface while working on it, and for the pictures in the docs.
use crate::state::*;
use crate::ui::*;
use crate::{layout, views};
use lumo_compose::{Bitmap, Gfx, Painter};
use lumo_core::agents::{Agent, Phase};
use lumo_core::color::{rgb, Color, Palette};
use lumo_core::config::{Agents, AppGroup, Config, Island};
use lumo_core::date::Date;
use lumo_core::edit::TextBox;
use lumo_core::feeds::{Sky, Town, Weather};
use lumo_core::i18n::tr;
use lumo_core::ics::Event;
use lumo_core::release::{Note, Release, Version};
use lumo_core::removal::{Entry, Remove};
use lumo_core::stash::{Picture, Sort, StashKind};
use lumo_core::store::{Habit, OwnEvent, QuickNote, Todo};
use lumo_core::tasks::Task;
use lumo_core::usage::{Plan, Window};
use lumo_core::{rect, Rect};
use lumo_platform as os;
use lumo_platform::image::Pixels;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::System::WinRT::*;

/// `what out.png [light] [en|pl|ru|…] [scale=1.5] [wall=picture.jpg] [accent=#rrggbb]`
/// With an accent the picture is used as it is, so that several views can be put back into one scene.
pub fn run(args: &[String]) -> Result<()> {
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
        let has = |f: &str| args.iter().any(|a| a == f);
        let val = |f: &str| args.iter().find_map(|a| a.strip_prefix(f)?.strip_prefix('='));
        lumo_core::i18n::set_language(args.iter().find(|a| lumo_core::i18n::find(a).is_some()).map_or("en", |a| a.as_str()));
        let gfx = Gfx::new()?;
        gfx.shared.set_locale(lumo_core::i18n::tag());
        let scale: f32 = val("scale").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let mut st = demo(!has("light"), val("wall"), val("accent").and_then(Color::parse));
        let name = args.first().map_or("bar", |s| s.as_str());
        if name == "layers" {
            let dir = std::path::PathBuf::from(args.get(1).map_or(".", |s| s.as_str()));
            let names: Vec<_> = args[2.min(args.len())..].iter().filter(|a| *a != "light" && lumo_core::i18n::find(a).is_none() && !a.contains('=')).collect();
            // Sharp enough to be seen from up close.
            crate::icons::SIZE.store(256, std::sync::atomic::Ordering::Relaxed);
            let picture = |f: &str| val(f).and_then(|p| os::image::load(p, 512).ok()).map(|p| Bitmap::new(p.w, p.h, p.bgra));
            let mut icons = std::collections::HashMap::from([("Notes".to_string(), picture("icon"))]);
            icons.insert(format!("{}{}", crate::icons::FACE, val("face").unwrap_or("")), picture("face"));
            let staged = || {
                let mut st = demo(!has("light"), None, val("accent").and_then(Color::parse));
                st.notes[0].face = val("face").map(|f| lumo_core::toast::Face { path: f.into(), round: true });
                if let Some(p) = val("cover").and_then(|p| os::image::load(p, 640).ok()) {
                    let tint = lumo_core::color::accent(&p.rgba());
                    st.cover = Some((Arc::new(p.clone()), Bitmap::new(p.w, p.h, p.bgra), tint));
                }
                st
            };
            return layers(&gfx, staged, icons, &dir, &names, scale);
        }
        let Some(list) = pick(&mut st, name) else {
            eprintln!("unknown view: {name}");
            std::process::exit(2);
        };
        let out = args.get(1).cloned().unwrap_or("out.png".into());
        // The first pass finds out which pictures are needed.
        for _ in 0..2 {
            gfx.shared.cut();
            let (w, h, px) = paint(&gfx, &st, &list, scale)?;
            let wanted: Vec<String> = st.wanted.borrow_mut().drain().collect();
            for k in wanted {
                let i = crate::icons::load(&k, None).map(|p| Bitmap::new(p.w, p.h, p.bgra));
                st.icons.borrow_mut().insert(k, i);
            }
            os::image::save_png(std::path::Path::new(&out), &Pixels { w, h, bgra: px })?;
        }
        for s in gfx.shared.cut() {
            eprintln!("does not fit: {s}");
        }
        Ok(())
    }
}

fn pick(st: &mut State, name: &str) -> Option<Vec<What>> {
    let page = |s: &str| Page::ALL.into_iter().find(|p| format!("{p:?}").to_lowercase() == s);
    let island = |s: &str| Island::ALL.iter().copied().find(|i| format!("{i:?}").to_lowercase() == s);
    Some(vec![match name {
        "bar" => {
            st.code = None;
            return Some(vec![]);
        }
        "bar-idle" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            return Some(vec![]);
        }
        "bar-call" => {
            st.code = None;
            st.track = None;
            st.live_call = Some(demo_call());
            return Some(vec![]);
        }
        "bar-recording" => {
            st.code = None;
            st.track = None;
            st.live_recording = Some(demo_recording());
            return Some(vec![]);
        }
        "bar-music" => {
            st.code = None;
            return Some(vec![]);
        }
        "bar-updating" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.update = new_version(true);
            st.update_dismissed = false;
            st.update.stage = Stage::Fetching(0.58);
            return Some(vec![]);
        }
        "bar-shelf" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            let now = Instant::now();
            st.shelf_add_paths(
                vec![
                    std::path::PathBuf::from(r"C:\Users\Ada\Documents\Q3-Roadmap.pdf"),
                    std::path::PathBuf::from(r"C:\Users\Ada\Pictures\hero-banner.png"),
                    std::path::PathBuf::from(r"C:\Users\Ada\Projects\lumo-assets"),
                ],
                now,
            );
            return Some(vec![]);
        }
        "bar-undo" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.undo = Some(UndoToast::new(UndoKind::Todos(vec![]), tr("Deleted"), Instant::now()));
            return Some(vec![]);
        }
        "bar-transfer" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.cfg.alerts.live_transfers = true;
            st.transfers = vec![os::downloads::LiveTransfer {
                id: "dl:lumo-demo".into(),
                kind: os::downloads::TransferKind::Download,
                name: "UnrealEngine-5.5.zip".into(),
                path: Some(std::path::PathBuf::from(r"C:\Users\Ada\Downloads\UnrealEngine-5.5.zip")),
                bytes_done: 640_000_000,
                bytes_total: Some(1_000_000_000),
                speed_bps: 28_400_000,
                pct: Some(0.64),
                completed: false,
            }];
            return Some(vec![]);
        }
        "shelf" => {
            let now = Instant::now();
            st.shelf.clear();
            st.shelf_next_id = 1;
            st.shelf.push(ShelfItem {
                id: 1,
                path: Some(std::path::PathBuf::from(r"C:\Users\Ada\Documents\Q3-Roadmap.pdf")),
                url: None,
                name: "Q3-Roadmap.pdf".into(),
                size: 2_480_128,
                is_dir: false,
                is_remote: false,
                ext: "pdf".into(),
                added_at: now,
            });
            st.shelf.push(ShelfItem {
                id: 2,
                path: Some(std::path::PathBuf::from(r"C:\Users\Ada\Pictures\hero-banner.png")),
                url: None,
                name: "hero-banner.png".into(),
                size: 1_194_400,
                is_dir: false,
                is_remote: false,
                ext: "png".into(),
                added_at: now,
            });
            st.shelf.push(ShelfItem {
                id: 3,
                path: Some(std::path::PathBuf::from(r"C:\Users\Ada\Projects\Release-Assets")),
                url: None,
                name: "Release-Assets".into(),
                size: 0,
                is_dir: true,
                is_remote: false,
                ext: String::new(),
                added_at: now,
            });
            st.shelf.push(ShelfItem::from_text(4, "https://github.com/MAGEXE1000/lumo".into(), now));
            st.cfg.drop.always_ready = true;
            st.cfg.drop.paired = vec![lumo_core::config::PairedPhone {
                id: "0123456789abcdef".into(),
                name: "Pixel 9 Pro".into(),
                token: "0123456789abcdef0123456789abcdef".into(),
                added_at: 1_767_225_600,
            }];
            st.drop.active = false;
            What::Shelf
        }
        "shelf-empty" => {
            st.shelf.clear();
            st.drag_over_shelf = false;
            What::Shelf
        }
        "shelf-drop" | "shelf-drop-receiving" => {
            let now = Instant::now();
            st.shelf.clear();
            st.shelf.push(ShelfItem {
                id: 1,
                path: Some(std::path::PathBuf::from(r"C:\Users\Ada\Documents\Q3-Roadmap.pdf")),
                url: None,
                name: "Q3-Roadmap.pdf".into(),
                size: 2_480_128,
                is_dir: false,
                is_remote: false,
                ext: "pdf".into(),
                added_at: now,
            });
            st.cfg.drop.always_ready = true;
            st.cfg.drop.paired = vec![lumo_core::config::PairedPhone {
                id: "0123456789abcdef".into(),
                name: "Pixel 9 Pro".into(),
                token: "0123456789abcdef0123456789abcdef".into(),
                added_at: 1_767_225_600,
            }];
            let url = "http://192.168.1.42:48321/?t=a9f3c2".to_string();
            st.drop = DropState {
                active: true,
                qr: lumo_core::qr::QrCode::encode(url.as_bytes()),
                url,
                pin: "a9f3c2".into(),
                lan_ip: "192.168.1.42".into(),
                port: 48321,
                incoming: (name == "shelf-drop-receiving")
                    .then(|| ("IMG_20270101_1842.jpg".into(), 6_400_000, 10_000_000)),
                batch: (name == "shelf-drop-receiving").then_some((2, 4)),
                last_received: None,
                received_count: 2,
                error: None,
            };
            What::Shelf
        }
        "drop-preview" => {
            let now = Instant::now();
            st.drop_preview = Some(DropPreview {
                name: "IMG_20270101_2148.jpg".into(),
                size: 2_480_128,
                kind: DropPreviewKind::File {
                    path: r"C:\Users\Ada\Downloads\IMG_20270101_2148.jpg".into(),
                    count: 1,
                },
                shelf_id: Some(1),
                shown_at: now,
            });
            What::DropPreview
        }
        "shot-editor" => {
            let (w, h) = (640u32, 380u32);
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    let fx = x as f32 / w as f32;
                    let fy = y as f32 / h as f32;
                    bgra[i] = (34.0 + fx * 52.0 + (1.0 - fy) * 24.0) as u8;
                    bgra[i + 1] = (24.0 + fy * 38.0 + fx * 18.0) as u8;
                    bgra[i + 2] = (20.0 + (1.0 - fx) * 32.0 + fy * 16.0) as u8;
                    bgra[i + 3] = 255;
                }
            }
            let pixels = std::sync::Arc::new(os::image::Pixels { w, h, bgra: bgra.clone() });
            let bmp = Bitmap::new(w, h, bgra);
            let mut doc = lumo_core::annotate::AnnotationDoc::default();
            doc.push(lumo_core::annotate::Annotation {
                kind: lumo_core::annotate::AnnotationKind::Rect { a: (0.14, 0.18), b: (0.46, 0.56) },
                color: 0xFFFF453A,
                thickness: 3.5,
            });
            doc.push(lumo_core::annotate::Annotation {
                kind: lumo_core::annotate::AnnotationKind::Arrow { from: (0.68, 0.72), to: (0.47, 0.52) },
                color: 0xFFFFD60A,
                thickness: 4.0,
            });
            doc.push(lumo_core::annotate::Annotation {
                kind: lumo_core::annotate::AnnotationKind::Blur { a: (0.56, 0.18), b: (0.86, 0.34) },
                color: 0xFFFFFFFF,
                thickness: 3.5,
            });
            st.editor = EditorState {
                pixels: Some(pixels),
                bitmap: Some(bmp),
                source_path: None,
                tool: lumo_core::annotate::AnnotationTool::Arrow,
                color: 0xFFFF453A,
                thickness: 3.5,
                doc,
                active: None,
                crop_drag: None,
                text_at: None,
                canvas_rect: std::cell::Cell::new(Rect::default()),
                saved_notice: None,
            };
            What::ShotEditor
        }
        "settings-capture" => What::Settings(Page::Capture),
        "bar-ai" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            seed_demo_ai_accounts(st);
            return Some(vec![]);
        }
        "bar-live-float" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.cfg.ai.show_island = false;
            st.cfg.alerts.keep_live_visible = true;
            st.cfg.bar.order = vec![Island::Activity];
            st.live_call = Some(demo_call());
            return Some(vec![]);
        }
        "voice" => {
            seed_demo_voice(st, VoicePage::Mixer, VoiceTab::Dynamics);
            st.voice.mixer_slide = VoiceMixerSlide::Input;
            What::Voice
        }
        "voice-outputs" => {
            seed_demo_voice(st, VoicePage::Mixer, VoiceTab::Dynamics);
            st.voice.mixer_slide = VoiceMixerSlide::Outputs;
            What::Voice
        }
        "bar-groups" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.cfg.bar.bar_groups = vec![lumo_core::config::BarGroup {
                id: "dev-group".into(),
                name: "Dev".into(),
                apps: vec![
                    "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into(),
                    "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(),
                    "MSEdge".into(),
                ],
            }];
            return Some(vec![]);
        }
        "bar-group-popup" => {
            st.cfg.bar.bar_groups = vec![lumo_core::config::BarGroup {
                id: "dev-group".into(),
                name: "Dev".into(),
                apps: vec![
                    "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into(),
                    "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(),
                    "MSEdge".into(),
                ],
            }];
            What::BarGroup("dev-group".into())
        }
        "bar-split" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.cfg.bar.set_island_edge(Island::Clock, lumo_core::config::FloatEdge::Top);
            st.cfg.bar.set_island_edge(Island::Status, lumo_core::config::FloatEdge::Top);
            return Some(vec![]);
        }
        "start-center" => {
            st.cfg.bar.center_start = true;
            What::Start
        }
        "tray" => {
            populate_demo_tray(st);
            st.cfg.bar.hidden_tray = vec!["exe:mstsc".into()];
            What::Background
        }
        "settings-cursors" => What::Settings(Page::Cursors),
        "voice-fx" => {
            seed_demo_voice(st, VoicePage::Fx, VoiceTab::Dynamics);
            What::Voice
        }
        "voice-tone" => {
            seed_demo_voice(st, VoicePage::Fx, VoiceTab::Tone);
            What::Voice
        }
        "voice-effects" => {
            seed_demo_voice(st, VoicePage::Fx, VoiceTab::Effects);
            What::Voice
        }
        "ai" => {
            seed_demo_ai_accounts(st);
            What::Ai
        }
        "vault" => {
            seed_demo_vault(st, true);
            What::Vault
        }
        "vault-locked" => {
            seed_demo_vault(st, false);
            What::Vault
        }
        "accounts" => {
            seed_demo_ai_accounts(st);
            seed_demo_vault(st, true);
            st.accounts_tab = AccountsTab::Ai;
            What::Accounts
        }
        "bar-charging" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.battery = Some(os::power::Battery { percent: 60, charging: true, plugged: true, saver: false, minutes: None });
            return Some(vec![]);
        }
        "bar-brightness" => {
            st.code = None;
            st.brightness_osd = Some((0.72, Instant::now() + Duration::from_secs(60)));
            return Some(vec![]);
        }
        "bar-vol-osd" => {
            st.code = None;
            st.app_vol_osd = Some(AppVolOsd {
                seq: 1,
                app: "MSEdge".into(),
                exe: r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into(),
                level: 44,
                muted: false,
                matched_app: true,
                until: Instant::now() + Duration::from_secs(60),
            });
            return Some(vec![]);
        }
        "bar-otp" => {
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.code = Some(Code {
                digits: "482913".into(),
                from: "GitHub".into(),
                copied: false,
                copied_at: None,
                compact: false,
                until: Instant::now() + Duration::from_secs(60),
            });
            return Some(vec![]);
        }
        "bar-update" => {
            st.code = None;
            st.track = None;
            st.events.clear();
            st.own.clear();
            st.update = new_version(true);
            st.update_dismissed = false;
            return Some(vec![]);
        }
        "home" => What::Home,
        "home-call" => {
            st.live_call = Some(demo_call());
            What::Home
        }
        "home-timer" => {
            st.home_focus = HomeFocus::Timer;
            st.timer_expanded = true;
            st.home_split.set(0.61);
            What::Home
        }
        "home-todo" => {
            st.home_focus = HomeFocus::Todo;
            st.home_split.set(0.39);
            What::Home
        }
        "home-mono" => {
            st.cfg.look.set_theme(lumo_core::config::ThemePart::Everywhere, lumo_core::color::ColorTheme::Monochrome);
            st.pal = Palette::for_theme(st.pal.dark, lumo_core::color::ColorTheme::Monochrome, st.cfg.look.tint, st.cfg.look.panel_look.pack(), st.cfg.look.outline);
            What::Home
        }
        "settings-mono" => {
            st.cfg.look.set_theme(lumo_core::config::ThemePart::Everywhere, lumo_core::color::ColorTheme::Monochrome);
            st.pal = Palette::for_theme(st.pal.dark, lumo_core::color::ColorTheme::Monochrome, st.cfg.look.tint, st.cfg.look.panel_look.pack(), st.cfg.look.outline);
            What::Settings(Page::Look)
        }
        "home-smooth" | "home-pebbles" | "home-graphite" | "home-ink" | "home-glow" | "home-poster" => {
            let look = match name {
                "home-smooth" => lumo_core::config::PanelLook::Smooth,
                "home-pebbles" => lumo_core::config::PanelLook::Pebbles,
                "home-graphite" => lumo_core::config::PanelLook::Graphite,
                "home-ink" => lumo_core::config::PanelLook::Ink,
                "home-glow" => lumo_core::config::PanelLook::Glow,
                _ => lumo_core::config::PanelLook::Poster,
            };
            st.cfg.look.panel_look = look;
            st.pal = Palette::for_pack(st.pal.dark, look.pack().default_accent(st.pal.dark), st.cfg.look.tint, look.pack(), st.cfg.look.outline);
            What::Home
        }
        "spaces" => {
            st.active_space = st.cfg.spaces.items.first().map(|s| s.id.clone());
            What::Spaces
        }
        "edit-space" => {
            if let Some(sp) = st.cfg.spaces.items.first().cloned() {
                st.drafts.insert(Field::SpaceName, TextBox::new(&sp.name));
                st.space_draft = Some(sp);
                st.space_draft_is_new = false;
            }
            What::EditSpace
        }
        "habits" => What::Habits,
        "calc" => {
            st.calc_expr = "249×15%".into();
            st.calc_result = "37.35".into();
            What::Calc
        }
        "convert" => {
            st.drafts.insert(Field::Convert, TextBox::new("10"));
            st.convert_cat = lumo_core::convert::Category::Length;
            st.convert_from = lumo_core::convert::Unit::Km;
            st.convert_to = lumo_core::convert::Unit::Mi;
            What::Convert
        }
        "disk" => {
            seed_demo_disk(st, DiskMode::Quick);
            st.usb_drives = vec![
                os::usb::RemovableDrive {
                    letter: 'E',
                    label: "SanDisk Extreme".into(),
                    total_bytes: 128_000_000_000,
                    free_bytes: 74_200_000_000,
                },
                os::usb::RemovableDrive {
                    letter: 'F',
                    label: "Backup SSD".into(),
                    total_bytes: 512_000_000_000,
                    free_bytes: 210_500_000_000,
                },
            ];
            What::Disk
        }
        "disk-deep" => {
            seed_demo_disk(st, DiskMode::Deep);
            What::Disk
        }
        "call" => {
            st.live_call = Some(demo_call());
            st.call_levels = os::audio::CallLevels { you: 0.62, others: 0.44, mic_muted: false, call_muted: false };
            seed_demo_voice(st, VoicePage::Mixer, VoiceTab::Dynamics);
            What::Call
        }
        "recording" => {
            st.live_call = None;
            st.live_recording = Some(demo_recording());
            What::Call
        }
        "background" => {
            populate_demo_tray(st);
            What::Background
        }
        "notifications" => What::Notifications,
        "notifications-expanded" => {
            let utc = os::util::now();
            st.notes.insert(
                0,
                os::notify::Note {
                    id: 101,
                    app: "WhatsApp".into(),
                    aumid: "WhatsApp".into(),
                    title: "Maya".into(),
                    body: "Are we still on for lunch at 12:30?".into(),
                    at: utc - 90,
                    face: None,
                    link: None,
                },
            );
            st.notes.insert(
                1,
                os::notify::Note {
                    id: 102,
                    app: "WhatsApp".into(),
                    aumid: "WhatsApp".into(),
                    title: "Maya".into(),
                    body: "I can grab a table by the window".into(),
                    at: utc - 180,
                    face: None,
                    link: None,
                },
            );
            st.notes.insert(
                2,
                os::notify::Note {
                    id: 103,
                    app: "WhatsApp".into(),
                    aumid: "WhatsApp".into(),
                    title: "Design Team".into(),
                    body: "Jorge uploaded the final icons".into(),
                    at: utc - 420,
                    face: None,
                    link: None,
                },
            );
            st.expanded_note_groups.insert("whatsapp".into());
            What::Notifications
        }
        "uninstall-done" => {
            st.uninstall = Some(UninstallState {
                app_id: "Discord".into(),
                app_name: "Discord".into(),
                force: false,
                recycle_bin: true,
                plan: None,
                stage: os::uninstall::UninstallStage::Done,
                detail: tr("Removed cleanly").into(),
                report: Some(os::uninstall::UninstallReport {
                    app_id: "Discord".into(),
                    ok: true,
                    removed_count: 4,
                    freed_bytes: 598_402_048,
                    scheduled_reboot: 0,
                    cancelled: false,
                    message: tr("Removed cleanly").into(),
                }),
                inspecting: false,
                running: false,
            });
            What::Uninstall
        }
        "tasks" | "tasks-perf" => {
            let mut s = os::taskmgr::TaskMgrSampler::new();
            let _ = s.sample(false, false, false);
            let snap = s.sample(true, false, true);
            st.tasks_mgr.tab = if name == "tasks-perf" { TaskTab::Performance } else { TaskTab::Processes };
            if let Some(first) = snap.groups.first() {
                st.tasks_mgr.selected_group = Some(first.key.clone());
                st.tasks_mgr.expanded.insert(first.key.clone());
            }
            st.tasks_mgr.snapshot = Some(snap);
            What::Tasks
        }
        "toast-gmail" => {
            let px = crate::icons::render_mail_brand("gmail");
            st.icons.borrow_mut().insert(format!("{}gmail", crate::icons::MAIL_BRAND), Some(Bitmap::new(px.w, px.h, px.bgra)));
            let note = os::notify::Note {
                id: 0x7E00_0042,
                app: "Gmail".into(),
                aumid: "lumo:mail:gmail:user@gmail.com:42".into(),
                title: "Alex Rivera".into(),
                body: "Weekend trip — Flight tickets attached!".into(),
                at: st.now - 10,
                face: None,
                link: None,
            };
            st.toast = Some(Toast::new(note, Duration::from_secs(6), To::Sender));
            What::Toast
        }
        "uninstall" => {
            st.uninstall = Some(UninstallState {
                app_id: "Discord".into(),
                app_name: "Discord".into(),
                force: false,
                recycle_bin: true,
                plan: Some(os::uninstall::UninstallPlan {
                    app_id: "Discord".into(),
                    app_name: "Discord".into(),
                    remove: Remove::No,
                    quiet_command: Some(r"C:\Users\Ada\AppData\Local\Discord\Update.exe --uninstall -s".into()),
                    install_dir: Some(r"C:\Users\Ada\AppData\Local\Discord".into()),
                    locking_procs: vec![os::uninstall::LockingProcess {
                        pid: 4820,
                        name: "Discord.exe".into(),
                        exe: r"C:\Users\Ada\AppData\Local\Discord\app-1.0.9165\Discord.exe".into(),
                    }],
                    remnants: vec![
                        os::uninstall::Remnant {
                            kind: os::uninstall::RemnantKind::InstallDir,
                            path: r"C:\Users\Ada\AppData\Local\Discord".into(),
                            bytes: 412_000_000,
                            selected: true,
                            needs_elevation: false,
                        },
                        os::uninstall::Remnant {
                            kind: os::uninstall::RemnantKind::AppData,
                            path: r"C:\Users\Ada\AppData\Roaming\discord".into(),
                            bytes: 186_400_000,
                            selected: true,
                            needs_elevation: false,
                        },
                        os::uninstall::Remnant {
                            kind: os::uninstall::RemnantKind::Shortcut,
                            path: r"C:\Users\Ada\Desktop\Discord.lnk".into(),
                            bytes: 2_048,
                            selected: true,
                            needs_elevation: false,
                        },
                        os::uninstall::Remnant {
                            kind: os::uninstall::RemnantKind::RegistryKey,
                            path: r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Discord".into(),
                            bytes: 0,
                            selected: true,
                            needs_elevation: false,
                        },
                    ],
                    total_bytes: 598_402_048,
                    needs_elevation: false,
                    is_protected: false,
                }),
                stage: os::uninstall::UninstallStage::Inspecting,
                detail: String::new(),
                report: None,
                inspecting: false,
                running: false,
            });
            What::Uninstall
        }
        "mail" => {
            populate_demo_mail(st, false);
            What::Mail
        }
        "mail-select" => {
            populate_demo_mail(st, false);
            st.mail.selecting = true;
            st.mail.selected.insert(101);
            st.mail.selected.insert(102);
            What::Mail
        }
        "mail-starred" => {
            populate_demo_mail(st, false);
            st.mail.folder = os::mail::MailFolder::Starred;
            st.mail.messages = st.mail.messages_by_folder.get(&os::mail::MailFolder::Starred).cloned().unwrap_or_default();
            What::Mail
        }
        "mail-read" | "mail-reader" | "mail-forward" => {
            populate_demo_mail(st, false);
            st.mail.open_uid = Some(101);
            st.mail.open_body = Some((101, "All workspace checks and visual renders passed cleanly.\n\nReady to ship Lumo.".into()));
            st.mail.open_rich = Some((
                101,
                os::mail::RichBody {
                    from_name: "GitHub".into(),
                    from_addr: "notifications@github.com".into(),
                    to: "ada@gmail.com".into(),
                    cc: String::new(),
                    date: "Mon, 28 Dec 2026 20:15:00 +0000".into(),
                    subject: "Pull request #42 merged cleanly".into(),
                    message_id: "<pr-42@github.com>".into(),
                    reply_to: "notifications@github.com".into(),
                    list_unsubscribe_url: Some("https://github.com/notifications/unsubscribe/demo".into()),
                    list_unsubscribe_mailto: None,
                    list_unsubscribe_post: true,
                    text: "All workspace checks and visual renders passed cleanly.".into(),
                    blocks: vec![
                        os::mail::MailBlock::Heading("Release summary".into()),
                        os::mail::MailBlock::Paragraph("All workspace checks and visual renders passed cleanly with zero warnings.".into()),
                        os::mail::MailBlock::Paragraph("Ready to ship Lumo.".into()),
                    ],
                    links: vec![os::mail::MailLink { label: "View pull request #42".into(), url: "https://github.com/MAGEXE1000/lumo/pull/42".into() }],
                    attachments: vec![("release-notes.pdf".into(), 48_200)],
                },
            ));
            if name == "mail-reader" {
                st.mail.reply_open = true;
                st.drafts.insert(Field::MailReply, TextBox::new("Looks great, merging into release now!"));
            } else if name == "mail-forward" {
                st.mail.forward_open = true;
                st.drafts.insert(Field::MailForwardTo, TextBox::new("alex@studio.dev"));
                st.drafts.insert(Field::MailForwardNote, TextBox::new("FYI — sharing the release summary."));
            }
            What::Mail
        }
        "mail-setup" => {
            populate_demo_mail(st, true);
            What::Mail
        }
        "toast" | "toast-msg" | "toast-multi" | "toast-shot" => {
            if name == "toast-shot" {
                copy(st);
                if let Some(s) = st.shot {
                    let snip_id = os::apps::snipping_tool_id().unwrap_or_else(|| "Microsoft.ScreenSketch_8wekyb3d8bbwe!App".into());
                    let n = os::notify::Note {
                        id: 0,
                        app: "Snipping Tool".into(),
                        aumid: snip_id,
                        title: "Screenshot copied".into(),
                        body: "Saved to your Screenshots folder".into(),
                        at: os::util::now(),
                        face: None,
                        link: None,
                    };
                    st.toast = Some(Toast::shot(s.id, n, Duration::from_secs(6)));
                }
            } else if name == "toast" {
                // Regular non-messaging app notification: TRUE big Windows app icon (no Open/Dismiss buttons).
                let n = os::notify::Note {
                    id: 9000,
                    app: "Terminal".into(),
                    aumid: "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into(),
                    title: "Build succeeded".into(),
                    body: "Lumo release binary compiled cleanly with zero warnings.".into(),
                    at: os::util::now(),
                    face: None,
                    link: None,
                };
                st.toast = Some(Toast::new(n, Duration::from_secs(6), To::Sender));
            } else {
                // Messaging notification: person/group picture BIG + true app icon in small circular badge on right!
                let mut face_px = vec![0u8; 64 * 64 * 4];
                for y in 0..64 {
                    for x in 0..64 {
                        let i = (y * 64 + x) * 4;
                        let dx = x as f32 - 32.0;
                        let dy = y as f32 - 24.0;
                        let head = dx * dx + dy * dy < 11.0 * 11.0;
                        let body = (x as f32 - 32.0).powi(2) / 22.0f32.powi(2) + (y as f32 - 58.0).powi(2) / 20.0f32.powi(2) < 1.0;
                        let (r, g, b) = if head || body { (245u8, 224u8, 210u8) } else { (44u8, 88u8, 128u8) };
                        face_px[i..i + 4].copy_from_slice(&[b, g, r, 255]);
                    }
                }
                let mut wa_px = vec![0u8; 48 * 48 * 4];
                for y in 0..48 {
                    for x in 0..48 {
                        let i = (y * 48 + x) * 4;
                        let dx = x as f32 - 24.0;
                        let dy = y as f32 - 24.0;
                        let inner = dx * dx + dy * dy < 11.0 * 11.0;
                        let ring = dx * dx + dy * dy < 15.0 * 15.0 && !inner;
                        let (r, g, b) = if ring { (255u8, 255u8, 255u8) } else { (37u8, 211u8, 102u8) };
                        wa_px[i..i + 4].copy_from_slice(&[b, g, r, 255]);
                    }
                }
                let face_path = "demo_maya_avatar.png".to_string();
                st.icons.borrow_mut().insert(format!("{}{face_path}", crate::icons::FACE), Some(Bitmap::new(64, 64, face_px)));
                st.icons.borrow_mut().insert("WhatsApp".into(), Some(Bitmap::new(48, 48, wa_px)));
                let n = os::notify::Note {
                    id: 9001,
                    app: "WhatsApp".into(),
                    aumid: "WhatsApp".into(),
                    title: "Maya".into(),
                    body: "Are we still on for lunch at 12:30?".into(),
                    at: os::util::now(),
                    face: Some(lumo_core::toast::Face { path: face_path, round: true }),
                    link: None,
                };
                st.toast = Some(Toast::new(n, Duration::from_secs(6), To::Sender));
                if name == "toast-multi" {
                    let n2 = os::notify::Note {
                        id: 9002,
                        app: "ZapFast".into(),
                        aumid: "ZapFast".into(),
                        title: "Jorge".into(),
                        body: "Updated build is ready".into(),
                        at: os::util::now(),
                        face: None,
                        link: None,
                    };
                    st.toast_queue.push_back(Toast::new(n2, Duration::from_secs(6), To::Sender));
                }
            }
            What::Toast
        }
        "music" => What::Music,
        "music-lyrics" => {
            st.lyrics_open = true;
            st.lyrics_loading = false;
            st.lyrics_key = os::lyrics::cache_key("Northern Lights", "The Quiet Hours");
            st.lyrics = Some(os::lyrics::Lyrics {
                synced: vec![
                    os::lyrics::LyricLine { time: 62.0, text: "Across the frozen water, fading into blue".into() },
                    os::lyrics::LyricLine { time: 72.0, text: "Quiet sparks are drifting underneath the moon".into() },
                    os::lyrics::LyricLine { time: 80.0, text: "Hold the silver horizon until the morning wakes".into() },
                    os::lyrics::LyricLine { time: 91.0, text: "Every lantern shining where the shoreline breaks".into() },
                    os::lyrics::LyricLine { time: 103.0, text: "Softly now the tide comes rolling back to stay".into() },
                ],
                plain: vec![],
                instrumental: false,
            });
            st.lyrics_line = Some(2);
            What::Music
        }
        "music-video" => {
            if let Some(t) = &mut st.track {
                t.app = "Brave".into();
                t.title = "I built a new windows theme in rust from scratch".into();
                t.artist = "YouTube · Brave".into();
                t.kind = os::media::MediaKind::Video;
                t.source_list = vec![
                    os::media::SourceInfo {
                        id: "Brave".into(),
                        label: "Brave".into(),
                        title: t.title.clone(),
                        artist: t.artist.clone(),
                        kind: os::media::MediaKind::Video,
                        playing: true,
                    },
                    os::media::SourceInfo {
                        id: "Spotify".into(),
                        label: "Spotify".into(),
                        title: "Northern Lights".into(),
                        artist: "The Quiet Hours".into(),
                        kind: os::media::MediaKind::Music,
                        playing: false,
                    },
                ];
            }
            What::Music
        }
        "music-pebbles" => {
            st.cfg.look.music_style = lumo_core::config::MusicStyle::Pebbles;
            What::Music
        }
        "music-poster" => {
            st.cfg.look.music_style = lumo_core::config::MusicStyle::Poster;
            What::Music
        }
        "music-ink" => {
            st.cfg.look.music_style = lumo_core::config::MusicStyle::Ink;
            What::Music
        }
        "music-tinted" => {
            st.cfg.look.music_style = lumo_core::config::MusicStyle::TintedCards;
            What::Music
        }
        "music-vinyl" => {
            st.cfg.look.music_style = lumo_core::config::MusicStyle::Vinyl;
            What::Music
        }
        "music-mini" => {
            st.cfg.look.music_style = lumo_core::config::MusicStyle::Mini;
            What::Music
        }
        "tools" => {
            st.calc_expr = "249×15%".into();
            st.calc_result = "37.35".into();
            st.drafts.insert(Field::Convert, TextBox::new("1 km"));
            What::Tools
        }
        "quick-notes" => {
            st.active_note = st.quick_notes.first().map(|n| n.id);
            if let Some(n) = st.quick_notes.first() {
                st.drafts.insert(Field::NoteTitle, TextBox::new(&n.title));
                st.drafts.insert(Field::NoteBody, TextBox::new(&n.body));
            }
            What::Notes
        }
        "month" => {
            st.month = true;
            st.tab = Tab::Todo;
            What::Home
        }
        "notes" => {
            st.home_drawer = Some(Tab::Notes);
            st.tab = Tab::Notes;
            What::Home
        }
        "start" => What::Start,
        "start-group" => {
            st.open_group = st.cfg.bar.start_groups.first().map(|g| g.id.clone());
            What::Start
        }
        "start-edit" => {
            st.start_editing = true;
            What::Start
        }
        "search" => {
            st.drafts.insert(Field::Search, TextBox::new("no"));
            st.field = Some(Field::Search);
            st.results = crate::search::results(st, "no");
            What::Start
        }
        "code" => What::Code,
        "update" | "updating" | "updated" | "stuck" => {
            st.update = new_version(name != "updated");
            match name {
                "updating" => st.update.stage = Stage::Fetching(0.46),
                "stuck" => st.update.stage = Stage::Failed(tr("What arrived is not what was published").into()),
                _ => {}
            }
            What::Update
        }
        "changelog" => {
            let u = new_version(false);
            st.changelog_version = Version::own();
            st.changelog_notes = u.release.map(|r| r.notes).unwrap_or_default();
            What::Changelog
        }
        "clips" | "clips-pictures" | "clips-search" | "clips-empty" | "clips-select" | "shot" | "pill-shot" => {
            copy(st);
            if name.ends_with("pictures") {
                st.sort = Sort::Pictures;
            }
            if name.ends_with("search") {
                st.drafts.insert(Field::Clips, TextBox::new("the"));
            }
            if name.ends_with("empty") {
                st.stash = Default::default();
            }
            st.field = Some(Field::Clips);
            st.clips = st.stash.find(st.draft(Field::Clips), st.sort);
            st.selected = st.newest();
            if name == "clips-select" {
                st.clips_selecting = true;
                for id in st.clips.iter().take(2).copied() {
                    st.clips_selected.insert(id);
                }
            }
            match name {
                "shot" => What::Shot,
                "pill-shot" => {
                    (st.track, st.code) = (None, None);
                    st.live_call = None;
                    st.live_recording = None;
                    st.events.clear();
                    st.own.clear();
                    What::Island(Island::Pill)
                }
                _ => What::Clips,
            }
        }
        "about" => {
            st.update = new_version(true);
            What::Settings(Page::About)
        }
        "newer" => {
            st.update = new_version(true);
            What::Home
        }
        "switcher" => What::Switcher,
        "windows" => What::Windows("Notes".into()),
        "media-preview" | "media-paused" => {
            let id = "MSEdge";
            st.players.push(os::media::Player { key: 1, app: id.into(), playing: name == "media-preview", can_play_pause: true, can_prev: true, can_next: true });
            st.owner.insert(401, id.into());
            st.wins.push(os::wins::Win { hwnd: 401, title: "Northern Lights – The Quiet Hours".into(), aumid: id.into(), exe: String::new(), pid: 1, minimized: true, monitor: 1 });
            What::Windows(id.into())
        }
        "carried" => What::Carried(61),
        "quick" => {
            st.caffeine = CaffeineState { active: true, until: None, label: "Until closed".into() };
            st.usb_drives = vec![os::usb::RemovableDrive {
                letter: 'E',
                label: "SanDisk Extreme".into(),
                total_bytes: 128_000_000_000,
                free_bytes: 74_200_000_000,
            }];
            What::Quick(Quick::Main)
        }
        "quick-charging" => {
            st.battery = Some(os::power::Battery { percent: 60, charging: true, plugged: true, saver: false, minutes: None });
            What::Quick(Quick::Main)
        }
        "quick-look" => What::Quick(Quick::Look),
        "quick-pebbles" => {
            let l = lumo_core::config::PanelLook::Pebbles;
            st.cfg.look.panel_look = l;
            st.pal = Palette::for_pack(st.pal.dark, l.pack().default_accent(st.pal.dark), st.cfg.look.tint, l.pack(), st.cfg.look.outline);
            What::Quick(Quick::Main)
        }
        "quick-graphite" => {
            let l = lumo_core::config::PanelLook::Graphite;
            st.cfg.look.panel_look = l;
            st.pal = Palette::for_pack(st.pal.dark, l.pack().default_accent(st.pal.dark), st.cfg.look.tint, l.pack(), st.cfg.look.outline);
            What::Quick(Quick::Main)
        }
        "quick-ink" => {
            let l = lumo_core::config::PanelLook::Ink;
            st.cfg.look.panel_look = l;
            st.pal = Palette::for_pack(st.pal.dark, l.pack().default_accent(st.pal.dark), st.cfg.look.tint, l.pack(), st.cfg.look.outline);
            What::Quick(Quick::Main)
        }
        "quick-glow" => {
            let l = lumo_core::config::PanelLook::Glow;
            st.cfg.look.panel_look = l;
            st.pal = Palette::for_pack(st.pal.dark, l.pack().default_accent(st.pal.dark), st.cfg.look.tint, l.pack(), st.cfg.look.outline);
            What::Quick(Quick::Main)
        }
        "quick-poster" => {
            let l = lumo_core::config::PanelLook::Poster;
            st.cfg.look.panel_look = l;
            st.pal = Palette::for_pack(st.pal.dark, l.pack().default_accent(st.pal.dark), st.cfg.look.tint, l.pack(), st.cfg.look.outline);
            What::Quick(Quick::Main)
        }
        "tray-quick" | "tray-pins" | "tray-bar" => {
            for (id, label) in [
                ("Microsoft.Windows.Explorer", "Explorer"),
                (r"C:\Windows\System32\notepad.exe", "Notepad"),
                (r"C:\Windows\System32\Taskmgr.exe", "Task Manager"),
                ("MSEdge", "Microsoft Edge"),
                (r"C:\Windows\System32\SnippingTool.exe", "Snipping Tool"),
                (r"C:\Windows\System32\mstsc.exe", "Remote Desktop"),
            ] {
                let Some(p) = crate::icons::load(id, None) else { continue };
                let i = st.tray.len();
                st.icons.borrow_mut().insert(format!("tray:{i}"), Some(Bitmap::new(p.w, p.h, p.bgra.clone())));
                let mut icon = os::tray::Icon::default();
                icon.tip = label.into();
                icon.pin_key = id.into();
                icon.image = Some(Arc::new(p));
                st.tray.push(icon);
                if matches!(i, 0 | 2 | 3) {
                    st.cfg.bar.toggle_tray_pin(id);
                }
            }
            match name {
                "tray-bar" => {
                    st.cfg.bar.order.retain(|i| !matches!(i, Island::Wallpaper | Island::Github | Island::Ai));
                    st.tasks.retain(|t| matches!(t.id.as_str(), "Microsoft.Windows.Explorer" | "MSEdge" | "Notes"));
                    st.code = None;
                    return Some(vec![]);
                }
                "tray-quick" => What::Quick(Quick::Main),
                _ => What::Quick(Quick::Tray),
            }
        }
        "wifi" | "wifi-refreshing" => {
            st.net.scanning = name == "wifi-refreshing";
            What::Quick(Quick::Wifi)
        }
        "bluetooth" => What::Quick(Quick::Bluetooth),
        "mixer" | "mixer-empty" => {
            st.mixer = true;
            if name == "mixer-empty" {
                st.sound.sessions.clear();
            }
            What::Quick(Quick::Main)
        }
        "sound" => What::Quick(Quick::Sound),
        "power" => What::Quick(Quick::Power),
        "weather" => What::Weather,
        "weather-partly" | "weather-cloudy" | "weather-rain" | "weather-storm" | "weather-snow" | "weather-partly-night" => {
            let (sky, day) = match name {
                "weather-partly" => (Sky::Partly, true),
                "weather-cloudy" => (Sky::Cloudy, true),
                "weather-rain" => (Sky::Rain, true),
                "weather-storm" => (Sky::Storm, true),
                "weather-snow" => (Sky::Snow, true),
                _ => (Sky::Partly, false),
            };
            if let Some(w) = st.weather.as_mut() {
                w.sky = sky;
                w.day = day;
                w.temp = 10.0;
                w.feels = 8.0;
                w.wind = 14.0;
                w.humidity = 72.0;
                if w.days.len() >= 4 {
                    w.days[0] = (w.days[0].0, 5.0, 11.0, sky);
                    w.days[1] = (w.days[1].0, 6.0, 13.0, Sky::Partly);
                    w.days[2] = (w.days[2].0, -3.0, 1.0, Sky::Snow);
                    w.days[3] = (w.days[3].0, 4.0, 12.0, Sky::Storm);
                }
            }
            st.cfg.weather.town = Some(Town { name: "Lyon".into(), region: "Auvergne-Rhône-Alpes".into(), lat: 45.76, lon: 4.83 });
            st.weather_anim_t = 0.0;
            What::Weather
        }
        "weather-night" => {
            if let Some(w) = st.weather.as_mut() {
                w.sky = lumo_core::feeds::Sky::Clear;
                w.day = false;
                w.temp = 18.0;
                w.feels = 17.0;
                w.wind = 10.0;
                w.humidity = 65.0;
                if w.days.len() >= 4 {
                    w.days[0] = (w.days[0].0, 9.0, 25.0, lumo_core::feeds::Sky::Clear);
                    w.days[1] = (w.days[1].0, 11.0, 25.0, lumo_core::feeds::Sky::Cloudy);
                    w.days[2] = (w.days[2].0, 15.0, 25.0, lumo_core::feeds::Sky::Cloudy);
                    w.days[3] = (w.days[3].0, 15.0, 27.0, lumo_core::feeds::Sky::Clear);
                }
            }
            if let Some(cw) = st.current_weather.as_mut() {
                cw.town = "García".into();
                cw.sky = lumo_core::feeds::Sky::Clear;
                cw.day = false;
                cw.full.temp = 18.0;
                cw.full.feels = 17.0;
                cw.full.wind = 10.0;
            }
            st.cfg.weather.town = Some(lumo_core::feeds::Town {
                name: "García".into(),
                region: "Nuevo León".into(),
                lat: 25.81,
                lon: -100.59,
            });
            What::Weather
        }
        "menu" => What::Menu(Menu::App("Notes".into())),
        "menu-bar" => What::Menu(Menu::Bar),
        "menu-start" => What::Menu(Menu::StartApp("Notes".into())),
        "menu-start-group" => {
            let gid = st.cfg.bar.start_groups.first().map(|g| g.id.clone()).unwrap_or_else(|| "grp-1".into());
            What::Menu(Menu::StartGroup(gid))
        }
        "menu-desktop" => What::Menu(Menu::Desktop),
        "menu-tray" => {
            populate_demo_tray(st);
            What::Menu(Menu::TrayApp(0))
        }
        "menu-language" => What::Menu(Menu::Language),
        "menu-uninstall" => What::Menu(Menu::Uninstall("Notes".into())),
        "tip" => What::Tip("Visual Studio Code".into()),
        "welcome0" => What::Welcome(0),
        "welcome1" => What::Welcome(1),
        "welcome2" => What::Welcome(2),
        _ => match name.split_once('-') {
            Some(("settings", "wallpaper")) => {
                st.cfg.look.wallpaper.preset = lumo_core::config::WallpaperPreset::NorthernAurora;
                st.cfg.look.wallpaper.live = true;
                st.cfg.look.wallpaper.live_speed = 1.0;
                st.cfg.look.wallpaper.pause_when_covered = true;
                st.has_wallpaper_backup = true;
                What::Settings(Page::Wallpaper)
            }
            Some(("settings", p)) => What::Settings(page(p)?),
            Some(("widget", i)) => What::Widget(island(i)?),
            Some(("pill", mode)) => {
                if mode != "music" {
                    st.track = None;
                }
                let soon = Instant::now() + Duration::from_secs(60);
                match mode {
                    "toast" => {
                        st.cfg.alerts.anchor = lumo_core::config::NotifyAnchor::InPill;
                        st.toast = st.notes.first().map(|n| Toast::new(n.clone(), Duration::from_secs(6), To::Sender));
                    }
                    "party-toast" => {
                        st.cfg.alerts.anchor = lumo_core::config::NotifyAnchor::InPill;
                        let n = os::notify::Note {
                            id: 9002,
                            app: "Xbox Party".into(),
                            aumid: "Microsoft.XboxGamingOverlay".into(),
                            title: "Party connected".into(),
                            body: "Alex & Jordan joined · Click pill for controls".into(),
                            at: os::util::now(),
                            face: None,
                            link: None,
                        };
                        st.toast = Some(Toast::new(n, Duration::from_secs(6), To::Sender));
                    }
                    "call" => {
                        st.live_call = Some(demo_call());
                        return Some(vec![What::Island(Island::Activity)]);
                    }
                    "agent" => st.agents = Some(vec![agent("Dark theme for the settings", Phase::Question)]),
                    "agents" => st.agents = Some(vec![agent("Dark theme for the settings", Phase::Working), agent("Release notes", Phase::Working)]),
                    "code" => {}
                    "code-copied" => {
                        if let Some(c) = &mut st.code {
                            c.copied = true;
                            c.copied_at = Some(Instant::now());
                            c.compact = false;
                        }
                    }
                    "code-compact" => {
                        if let Some(c) = &mut st.code {
                            c.copied = true;
                            c.copied_at = Some(Instant::now());
                            c.compact = true;
                        }
                    }
                    "volume" => st.volume_until = Some(soon),
                    "timer" => st.timer = Some(Timer { total: 1500, ends: Instant::now() + Duration::from_secs(1112), paused: None, focus: true }),
                    _ => {}
                }
                st.cfg.alerts.agents = Agents::All;
                if !matches!(mode, "code" | "code-copied" | "code-compact") {
                    st.code = None;
                }
                if mode == "next" {
                    st.events[0].start = st.now + 720;
                }
                What::Island(Island::Pill)
            }
            _ => return None,
        },
    }])
}

/// Somebody has been copying for a while; the pictures are the ones Windows comes with.
fn copy(st: &mut State) {
    let utc = os::util::now();
    let mut put = |k, ago, p| {
        st.stash.push(k, utc - ago, p);
    };
    let mut at = 86400 * 3;
    for (i, name) in [
        "Screen\\img105",
        "Wallpaper\\ThemeB\\img25",
        "Wallpaper\\ThemeC\\img30",
        "Screen\\img104",
        "Wallpaper\\ThemeD\\img33",
        "Wallpaper\\ThemeA\\img21",
        "Wallpaper\\Windows\\img19",
        "Screen\\img101",
    ]
    .into_iter()
    .enumerate()
    {
        let path = format!("C:\\Windows\\Web\\{name}.jpg");
        if let Ok(Pixels { w, h, .. }) = os::image::load(&path, 4096) {
            let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
            put(StashKind::Image(path), at, Some(Picture { w, h, bytes, shot: i % 2 == 1 }));
            at /= 3;
        }
    }
    put(StashKind::Text("#2f7cf6".into()), 400, None);
    put(
        StashKind::Text("The harbour office opens at eight. Bring the blue folder and both sets of keys, and ask for the tide table at the desk.\n\nThe boat leaves from the second pier.".into()),
        200,
        None,
    );
    put(StashKind::Files(vec![r"C:\Windows\notepad.exe".into(), r"C:\Windows\win.ini".into()]), 120, None);
    put(StashKind::Text("https://www.rust-lang.org/learn".into()), 50, None);
    if let Some(i) = st.stash.items.iter().find(|i| i.shot()) {
        st.shot = Some(Shot { id: i.id, until: Instant::now() + Duration::from_secs(60), away: false });
    }
}

/// The parts of views, each in a file of its own and without the glass, for putting them together elsewhere.
/// `layers.json` says where everything goes. A view can have a value: `pill-volume:0.4`, `search:timer 10`.
fn layers(gfx: &Rc<Gfx>, demo: impl Fn() -> State, mut icons: std::collections::HashMap<String, Option<Rc<Bitmap>>>, dir: &std::path::Path, names: &[&String], scale: f32) -> Result<()> {
    let _ = std::fs::create_dir_all(dir);
    let sh = &gfx.shared;
    let four = |r: Rect| serde_json::json!([r.x, r.y, r.w, r.h]);
    let hex = |c: Color| serde_json::json!([c.r, c.g, c.b, c.a]);
    let mut all = serde_json::Map::new();
    for (n, full) in names.iter().enumerate() {
        let (name, value) = full.split_once(':').unwrap_or((full, ""));
        let mut st = demo();
        let Some(list) = pick(&mut st, name) else {
            eprintln!("unknown view: {name}");
            continue;
        };
        let number = value.parse::<f32>().ok();
        match (name, number) {
            ("pill-volume", Some(v)) => st.sound.volume = v,
            ("pill-timer", Some(v)) => st.timer = Some(Timer { total: 600, ends: Instant::now(), paused: None, focus: false }).map(|t| Timer { ends: t.ends + Duration::from_secs_f32(v), ..t }),
            ("switcher", Some(v)) => {
                st.selected = v as usize;
                st.switch.truncate(6);
            }
            ("search", _) if !value.is_empty() => {
                st.drafts.insert(Field::Search, TextBox::new(value));
                st.results = crate::search::results(&st, value);
                st.selected = 0;
            }
            _ => {}
        }
        let mut ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        let whole = list.is_empty();
        let parts: Vec<(What, Rect)> = if whole {
            layout::islands(&st, sh, &mut ctx, None).into_iter().map(|(i, r)| (What::Island(i), r)).collect()
        } else {
            let s = views::size(&st, sh, ctx, &list[0]);
            vec![(list[0].clone(), rect(0.0, 0.0, s.0, s.1))]
        };
        for (what, r) in parts {
            let key = match &what {
                What::Island(i) if whole => format!("{full}/{}", format!("{i:?}").to_lowercase()),
                _ => full.to_string(),
            };
            let file = |k: &str| format!("{n}{}{k}.png", if whole { key.rsplit('/').next().unwrap_or("") } else { "" });
            let mut out = Out::default();
            // Twice: the first time finds out which pictures are needed.
            for _ in 0..2 {
                st.icons.borrow_mut().extend(icons.clone());
                let (w, h) = ((r.w * scale).ceil() as u32, (r.h * scale).ceil() as u32);
                let bgra = gfx.offscreen(w, h, scale, |p| {
                    p.inner(rect(0.0, 0.0, r.w, r.h), |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        views::draw(&mut ui, &what);
                        out = ui.out;
                    });
                    if let Some((a, h)) = out.body {
                        p.clip(a);
                        p.inner(rect(a.x, a.y, a.w, h), |p| views::body(&mut Ui::new(p, &st, ctx), &what));
                        p.unclip();
                    }
                })?;
                os::image::save_png(&dir.join(file("")), &Pixels { w, h, bgra })?;
                for k in st.wanted.borrow_mut().drain() {
                    icons.entry(k.clone()).or_insert_with(|| crate::icons::load(&k, None).map(|p| Bitmap::new(p.w, p.h, p.bgra)));
                }
            }
            let mut sprites = vec![];
            for (i, s) in out.sprites.iter().enumerate() {
                let (w, h) = ((s.r.w * scale * 1.5).ceil() as u32, (s.r.h * scale * 1.5).ceil() as u32);
                let bgra = gfx.offscreen(w, h, scale * 1.5, |p| draw_sprite(p, &st.pal, &s.draw, p.area()))?;
                let name = file(&format!("-{i}"));
                os::image::save_png(&dir.join(&name), &Pixels { w, h, bgra })?;
                sprites.push(serde_json::json!({ "key": s.key, "at": four(s.r), "file": name }));
            }
            let view = serde_json::json!({
                "file": file(""), "at": four(r), "radius": views::radius(&st, &what, r.h), "sprites": sprites,
                "ring": out.ring.map(|(r, q)| serde_json::json!([r.x, r.y, r.w, r.h, q])),
                "wave": out.wave.map(|(r, c)| serde_json::json!({ "at": four(r), "colour": hex(c) })),
                "caret": out.caret.map(four),
                "windows": out.thumbs.iter().map(|t| serde_json::json!({ "id": t.source, "at": four(t.at) })).collect::<Vec<_>>(),
                "spots": out.spots.iter().map(|s| serde_json::json!({ "name": s.label, "at": four(s.r) })).collect::<Vec<_>>(),
            });
            all.insert(key, view);
        }
        let p = &st.pal;
        all.insert("palette".into(), serde_json::json!({ "accent": hex(p.accent), "text": hex(p.text), "dim": hex(p.dim), "rim": hex(p.rim), "top": hex(p.tint.0), "bottom": hex(p.tint.1) }));
    }
    let _ = std::fs::write(dir.join("layers.json"), serde_json::Value::Object(all).to_string());
    Ok(())
}

fn new_version(newer: bool) -> Update {
    let own = Version::own();
    let item = |t: &str| Note::Item(t.into());
    let notes = vec![
        Note::Head("New".into()),
        item("Lumo updates itself: the center pill tells when there is a new version, one click brings it."),
        item("Windows can be moved to another screen by dragging their preview."),
        Note::Head("Better".into()),
        item("Alt+Tab lays windows out wider than tall."),
        item("Notifications show the picture of whoever wrote."),
    ];
    let version = if newer { Version(own.0, own.1 + 1, 0) } else { own };
    let release = Release { version, notes, url: String::new(), api: String::new(), size: 1, sum: String::new(), page: String::new() };
    Update { release: Some(release), stage: Stage::Rest, looked: Some(Date::new(2026, 5, 14).at(16 * 60)) }
}

fn agent(title: &str, phase: Phase) -> Agent {
    Agent { id: title.into(), title: title.into(), project: "Notes".into(), run: String::new(), phase }
}

fn glass(p: &mut Painter, st: &State, r: Rect, radius: f32) {
    for i in (1..=14).rev() {
        let g = i as f32 * 1.6;
        p.fill(rect(r.x - g, r.y - g + 5.0, r.w + 2.0 * g, r.h + 2.0 * g), radius + g, Color::BLACK.alpha(if st.pal.dark { 0.022 } else { 0.008 }));
    }
    if st.cfg.look.glass == lumo_core::config::Glass::Solid {
        p.fill(r, radius, st.pal.solid);
    } else {
        p.fill_gradient(r, radius, &[(0.0, st.pal.tint.0), (1.0, st.pal.tint.1)], false);
    }
    if st.pal.outline || !st.pal.dark {
        p.stroke(r, radius, 1.0, st.pal.rim);
    }
}

/// One view the way the compositor would show it.
pub fn view(p: &mut Painter, st: &State, ctx: Ctx, w: &What, r: Rect) -> Out {
    let pal = st.palette_for(w);
    let mut out = Out::default();
    p.inner(r, |p| {
        let mut ui = Ui::with_palette_offscreen(p, st, ctx, pal);
        views::draw(&mut ui, w);
        out = ui.out;
        for s in &out.sprites {
            draw_sprite(p, &pal, &s.draw, s.r);
        }
        if let Some((r, c)) = out.wave {
            for i in 0..5 {
                let h = r.h * [0.45, 0.8, 1.0, 0.6, 0.3][i];
                p.fill(rect(r.x + i as f32 * 5.0, r.cy() - h / 2.0, 3.0, h), 1.5, c);
            }
        }
        if let Some((_, r, frac, _, _, col, track)) = out.countdown {
            let rad = (r.w.min(r.h) / 2.0 - 2.0).max(2.0);
            p.ring(r.cx(), r.cy(), rad, 2.0, frac, col, track);
        }
        if let Some((r, t, s)) = &out.marquee {
            p.text(t, *r, *s);
        }
        if let Some(r) = out.caret {
            p.fill(r, 0.8, pal.accent);
        }
        for t in &out.thumbs {
            if let Some(clip) = t.clip {
                p.clip(clip);
            }
            p.fill_gradient(t.at, t.radius, &[(0.0, rgb(0x2b3350)), (1.0, rgb(0x10131f))], false);
            if t.clip.is_some() {
                p.unclip();
            }
        }
        if let Some((r, q)) = out.ring {
            p.stroke(r, q, 2.0, pal.accent);
        }
        if let Some((r, h)) = out.body {
            p.clip(r);
            p.inner(rect(r.x, r.y, r.w, h), |p| {
                let mut ui = Ui::with_palette_offscreen(p, st, ctx, pal);
                views::body(&mut ui, w);
                let o = ui.out;
                for s in &o.sprites {
                    draw_sprite(p, &pal, &s.draw, s.r);
                }
                if let Some((r, q)) = o.ring {
                    p.stroke(r, q, 2.0, pal.accent);
                }
                if let Some(c) = o.caret {
                    p.fill(c, 0.8, pal.accent);
                }
            });
            p.unclip();
        }
    });
    out
}
fn paint(gfx: &Rc<Gfx>, st: &State, list: &[What], scale: f32) -> Result<(u32, u32, Vec<u8>)> {
    let sh = &gfx.shared;
    let mut ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
    let split_bar = list.is_empty() && st.cfg.bar.has_split_edges();
    let (w, h) = match list.first() {
        None if split_bar => (1920.0, 280.0),
        None => (1920.0, (views::bar::pill_height(st) + layout::MARGIN * 2.0 + 30.0).max(130.0)),
        Some(x) => {
            let s = views::size(st, sh, ctx, x);
            (s.0 + 80.0, s.1 + 80.0)
        }
    };
    let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
    let px = gfx.offscreen(pw, ph, scale, |p| {
        match &st.wallpaper {
            Some(b) => p.image(b, p.area(), 0.0, 1.0),
            None => p.fill_gradient(p.area(), 0.0, &[(0.0, rgb(0x3a4a7a)), (1.0, rgb(0xb0688c))], true),
        }
        match list.first() {
            None => {
                if split_bar {
                    ctx.h = h;
                }
                let all = layout::islands(st, sh, &mut ctx, None);
                for (i, r) in all {
                    let r = if split_bar { r } else { r.offset(0.0, h - ctx.h) };
                    let what = What::Island(i);
                    glass(p, st, r, views::radius(st, &what, r.h));
                    view(p, st, ctx, &what, r);
                }
            }
            Some(x) => {
                let r = rect(40.0, 40.0, w - 80.0, h - 80.0);
                glass(p, st, r, views::radius(st, x, r.h));
                view(p, st, ctx, x, r);
            }
        }
    })?;
    Ok((pw, ph, px))
}

/// A made-up day, so that every view has something to show.
fn demo(dark: bool, wall: Option<&str>, accent: Option<Color>) -> State {
    let mut cfg = Config::default();
    cfg.general.name = "Ada".into();
    cfg.bar.order = vec![Island::Apps, Island::Pill, Island::Clock, Island::Status];
    cfg.weather.town = Some(Town { name: "Kraków".into(), region: "Małopolskie, Polska".into(), lat: 50.0, lon: 20.0 });
    cfg.feeds.github = "ada".into();
    cfg.bar.hidden_apps = vec!["Hidden".into()];
    let mut st = State::new(cfg, os::util::SystemLook { dark, transparency: true, animations: true, h24: true, language: "en", accent: None });
    let day = Date::new(2026, 5, 14);
    (st.now, st.day, st.selected_day) = (day.at(16 * 60 + 29), day, day);
    st.user = "Ada Nowak".into();
    let picture = match wall {
        Some(f) => os::image::load(f, if accent.is_some() { 4096 } else { 480 }).ok(),
        None => None,
    };
    if let (None, Some(a)) = (&picture, accent) {
        st.accent = a;
        st.cfg.bar.order.retain(|i| *i != Island::Wallpaper);
    }
    if let Some(mut p) = picture {
        match accent {
            Some(a) => {
                st.accent = a;
                st.cfg.bar.order.retain(|i| *i != Island::Wallpaper);
            }
            None => {
                st.accent = lumo_core::color::accent(&p.rgba()).unwrap_or(st.accent);
                p.blur(lumo_compose::glass::WALLPAPER_BLUR_RADIUS);
            }
        }
        st.wallpaper = Some(Bitmap::new(p.w, p.h, p.bgra));
    }
    let pack = st.cfg.look.panel_look.pack();
    st.pal = match accent {
        Some(acc) => Palette::for_pack(dark, acc, st.cfg.look.tint, pack, st.cfg.look.outline),
        None => Palette::for_theme(dark, st.cfg.look.color_theme, st.cfg.look.tint, pack, st.cfg.look.outline),
    };
    let app = |id: &str, name: &str, t: &str| os::apps::App { id: id.into(), name: name.into(), target: t.into(), ..Default::default() };
    st.apps = vec![
        app("Microsoft.Windows.Explorer", "Explorer", ""),
        app("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Notepad", ""),
        app("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Calculator", ""),
        app("Microsoft.Paint_8wekyb3d8bbwe!App", "Paint", ""),
        app("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Terminal", ""),
        app("MSEdge", "Microsoft Edge", ""),
        app("Notes", "Notes", ""),
        app("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", "Settings", ""),
    ];
    let notes = &mut st.apps[6];
    (notes.target, notes.remove) = (r"C:\Program Files\Notes\notes.exe".into(), Remove::Entry(Entry { name: "Notes".into(), ..Default::default() }));
    let ids: Vec<String> = st.apps.iter().map(|a| a.id.clone()).collect();
    st.cfg.bar.start_groups = vec![
        AppGroup {
            id: "work".into(),
            name: "Work".into(),
            apps: vec![
                "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into(),
                "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(),
                "Notes".into(),
            ],
        },
        AppGroup {
            id: "creative".into(),
            name: "Creative".into(),
            apps: vec!["Microsoft.Paint_8wekyb3d8bbwe!App".into(), "MSEdge".into()],
        },
    ];
    st.open_apps_count = 4;
    st.taskbar_pins = ids[..5].to_vec();
    st.tasks = ids
        .iter()
        .enumerate()
        .map(|(i, id)| Task { id: id.clone(), windows: if i % 2 == 0 { (0..1 + i as isize / 3).map(|k| (i * 10) as isize + k + 1).collect() } else { vec![] }, pinned: i < 5 })
        .collect();
    for t in &st.tasks {
        for w in &t.windows {
            st.owner.insert(*w, t.id.clone());
            let title = match w {
                1 => "Pictures",
                21 => "Calculator",
                41 => "cargo build",
                42 => "~/projects",
                61 => "Packing list",
                62 => "Recipes",
                _ => "Ideas for the garden",
            };
            st.wins.push(os::wins::Win { hwnd: *w, title: title.into(), aumid: t.id.clone(), exe: String::new(), pid: 1, minimized: w % 4 == 3, monitor: 1 });
        }
    }
    st.active = 21;
    st.attention.insert(61);
    st.switch = st.wins.iter().map(|w| w.hwnd).collect();
    st.selected = 1;
    let mut cover = vec![];
    for y in 0..96u32 {
        for x in 0..96u32 {
            let d = ((x as f32 - 60.0).hypot(y as f32 - 38.0) / 26.0).min(1.0);
            cover.extend_from_slice(&[(150.0 - 70.0 * d) as u8, (120.0 + 60.0 * (1.0 - d)) as u8, (240.0 - 60.0 * d - y as f32 * 0.6) as u8, 255]);
        }
    }
    let cover = Arc::new(Pixels { w: 96, h: 96, bgra: cover });
    let tint = lumo_core::color::accent(&cover.rgba());
    st.cover = Some((cover.clone(), Bitmap::new(96, 96, cover.bgra.clone()), tint));
    st.track = Some(os::media::Track {
        app: "MSEdge".into(),
        title: "Northern Lights".into(),
        artist: "The Quiet Hours".into(),
        cover: Some(cover),
        playing: true,
        position: 83.0,
        duration: 214.0,
        at: Instant::now(),
        can_next: true,
        can_prev: true,
        can_seek: true,
        sources: 2,
        kind: os::media::MediaKind::Music,
        source_list: vec![
            os::media::SourceInfo {
                id: "MSEdge".into(),
                label: "Edge".into(),
                title: "Northern Lights".into(),
                artist: "The Quiet Hours".into(),
                kind: os::media::MediaKind::Music,
                playing: true,
            },
            os::media::SourceInfo {
                id: "Spotify".into(),
                label: "Spotify".into(),
                title: "Midnight Echo".into(),
                artist: "Harbour Lights".into(),
                kind: os::media::MediaKind::Music,
                playing: false,
            },
        ],
    });
    let dev = |id: &str, name: &str, h| os::audio::Device { id: id.into(), name: name.into(), headphones: h };
    let ses = |exe: &str, volume, muted| os::audio::Session { exe: exe.into(), volume, muted, playing: true };
    st.sound = os::audio::Sound {
        volume: 0.62,
        muted: false,
        mic_muted: false,
        call_muted: false,
        device: "a".into(),
        devices: vec![dev("a", "CABLE Input (VB-Audio Virtual Cable)", true), dev("b", "Speakers (Realtek(R) Audio)", false)],
        input_device: "in-a".into(),
        input_devices: vec![dev("in-a", "CABLE Output (VB-Audio Virtual Cable)", false), dev("in-b", "Microphone (USB Studio Mic)", false)],
        sessions: vec![ses(r"C:\Windows\explorer.exe", 0.8, false), ses(r"C:\Windows\notepad.exe", 0.4, true), ses("", 0.5, false)],
        app_osd: None,
    };
    let wifi = |s: &str, signal, secure, known, connected, band: &str, security: &str| os::net::Wifi {
        ssid: s.into(),
        signal,
        secure,
        known,
        connected,
        profile: String::new(),
        band: band.into(),
        security: security.into(),
    };
    let bt = |n: &str, connected, battery| os::net::Bluetooth { name: n.into(), connected, battery };
    st.net = os::net::Net {
        online: true,
        name: "Lighthouse".into(),
        wireless: true,
        bars: 3,
        wifi: Some(true),
        scanning: false,
        bluetooth: Some(true),
        networks: vec![
            wifi("Lighthouse", 90, true, true, true, "5 GHz", "WPA3"),
            wifi("Harbour Guest", 70, false, false, false, "2.4 GHz", "Open"),
            wifi("Library", 40, true, false, false, "5 GHz", "WPA2"),
        ],
        blocked: false,
        failed: Some("Harbour Guest".into()),
        devices: vec![bt("Headphones", true, Some(80)), bt("Keyboard", false, None)],
        details: Some(os::net::WifiDetails {
            ssid: "Lighthouse".into(),
            signal_pct: 90,
            band: "5 GHz".into(),
            channel: 48,
            rx_mbps: 866,
            tx_mbps: 650,
            security: "WPA3".into(),
            ipv4: "192.168.1.42".into(),
            wifi_gen: "Wi-Fi 6 (802.11ax)".into(),
        }),
    };
    st.wifi_ask = Some("Library".into());
    st.battery = Some(os::power::Battery { percent: 78, charging: false, plugged: false, saver: false, minutes: Some(312) });
    st.screens = vec![os::power::Screen { monitor: 1, level: 0.7 }];
    st.mode = Some(os::power::Mode::Balanced);
    st.plans = vec![os::power::Plan { id: 1, name: "Balanced".into(), active: true }, os::power::Plan { id: 2, name: "High performance".into(), active: false }];
    const GB: u64 = 1 << 30;
    let disk = |letter, label: &str, free, total, busy| os::stats::Disk { letter, label: label.into(), free: free * GB, total: total * GB, busy };
    st.stats = os::stats::Stats { cpu: 0.41, mem_used: 27 * GB, mem_total: 32 * GB, disks: vec![disk('C', "", 296, 953, 0.23), disk('D', "Games", 120, 1862, 0.04)], down: 1.4e6, up: 9.2e4 };
    st.cpu = (0..60).map(|i| 0.25 + 0.2 * (i as f32 * 0.35).sin().abs() + if i % 13 == 0 { 0.25 } else { 0.0 }).collect();
    st.traffic = (0..60).map(|i| (6e5 + 5e5 * (i as f32 * 0.3).sin(), 1e5 + 8e4 * (i as f32 * 0.5).cos())).collect();
    st.top = [("explorer", 0.12, 900), ("notepad", 0.06, 420), ("regedit", 0.02, 300), ("write", 0.01, 210), ("hh", 0.01, 120), ("splwow64", 0.0, 80)]
        .iter()
        .map(|p| os::stats::Process { exe: format!(r"C:\Windows\{}.exe", p.0), cpu: p.1, memory: p.2 << 20 })
        .collect();
    st.memory_apps = [
        ("Microsoft Edge", "MSEdge", "MSEdge", 1420u64, true),
        ("Terminal", r"C:\Windows\System32\cmd.exe", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", 840, true),
        ("Explorer", r"C:\Windows\explorer.exe", "Microsoft.Windows.Explorer", 480, false),
        ("Notes", r"C:\Program Files\Notes\notes.exe", "Notes", 390, true),
        ("Paint", r"C:\Windows\System32\mspaint.exe", "Microsoft.Paint_8wekyb3d8bbwe!App", 310, true),
        ("Notepad", r"C:\Windows\notepad.exe", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", 220, true),
        ("Calculator", r"C:\Windows\System32\calc.exe", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", 160, true),
        ("Settings", r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", 145, true),
        ("Snipping Tool", r"C:\Windows\System32\SnippingTool.exe", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App", 118, true),
        ("Task Manager", r"C:\Windows\System32\Taskmgr.exe", r"C:\Windows\System32\Taskmgr.exe", 96, true),
    ]
    .iter()
    .map(|(name, exe, key, mb, can_close)| os::stats::MemoryApp {
        name: (*name).into(),
        exe: (*exe).into(),
        icon_key: (*key).into(),
        aumid: if key.contains('!') { (*key).into() } else { String::new() },
        memory: mb << 20,
        memory_mb: *mb,
        can_close: *can_close,
    })
    .collect();
    st.startup_apps = [
        ("hkcu:Lumo", "Lumo", "Lumo", r"C:\Users\Ada\AppData\Local\Lumo\lumo.exe", true),
        ("hkcu:Notes", "Notes", "Notes", r"C:\Program Files\Notes\notes.exe", true),
        ("hkcu:Terminal", "Terminal", "Windows Terminal", r"C:\Windows\System32\cmd.exe", false),
        ("hklm:Edge", "MSEdge", "Microsoft Edge", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", true),
        ("folder:Backup", "Backup.lnk", "Cloud Sync", r"C:\Windows\notepad.exe", false),
    ]
    .iter()
    .map(|(id, entry, name, exe, enabled)| os::startup::StartupApp {
        id: (*id).into(),
        entry_name: (*entry).into(),
        name: (*name).into(),
        command: (*exe).into(),
        exe: (*exe).into(),
        icon_key: (*exe).into(),
        kind: os::startup::StartupKind::HkcuRun,
        enabled: *enabled,
        writable: true,
    })
    .collect();
    st.disk_summary = Some(os::disk::DiskSummary {
        total_bytes: 953 * GB,
        used_bytes: 657 * GB,
        free_bytes: 296 * GB,
        reclaimable_bytes: 1_863_000_000,
        categories: vec![
            os::disk::CleanupCategory { kind: os::disk::CleanupKind::RecycleBin, bytes: 620_000_000, file_count: 14 },
            os::disk::CleanupCategory { kind: os::disk::CleanupKind::UserTemp, bytes: 410_000_000, file_count: 182 },
            os::disk::CleanupCategory { kind: os::disk::CleanupKind::BrowserCaches, bytes: 540_000_000, file_count: 890 },
            os::disk::CleanupCategory { kind: os::disk::CleanupKind::ShaderCache, bytes: 198_000_000, file_count: 42 },
            os::disk::CleanupCategory { kind: os::disk::CleanupKind::ThumbnailCache, bytes: 95_000_000, file_count: 18 },
        ],
    });
    let utc = os::util::now();
    let note = |id, app: &str, aumid: &str, title: &str, body: &str, ago| os::notify::Note {
        id,
        app: app.into(),
        aumid: aumid.into(),
        title: title.into(),
        body: body.into(),
        at: utc - ago,
        face: None,
        link: None,
    };
    st.notes = vec![
        note(1, "Mail", "MSEdge", "Olek Kowal", "Are we still on for tomorrow? I can bring the prints.", 240),
        note(2, "Calendar", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Design review", "Starts in 15 minutes in the small room", 3000),
    ];
    st.code = Some(Code { digits: "482913".into(), from: "Bank demo".into(), copied: false, copied_at: None, compact: false, until: Instant::now() + Duration::from_secs(60) });
    for (t, k) in [
        (500, StashKind::Text("https://www.rust-lang.org/learn".into())),
        (90, StashKind::Files(vec![r"C:\Windows\notepad.exe".into(), "b".into()])),
        (40, StashKind::Text("Meet at the north entrance, 13:00".into())),
        (5, StashKind::Code { code: "482913".into(), from: "Messages".into() }),
    ] {
        st.stash.push(k, utc - t, None);
    }
    st.stash.items[1].pinned = true;
    st.todos = [("Send the invoice", false), ("Water the plants", false), ("Book train tickets", true)]
        .iter()
        .enumerate()
        .map(|(i, t)| Todo { id: i as u64 + 1, text: t.0.into(), done: t.1, day })
        .collect();
    st.habits = vec![
        Habit { id: 1, name: "Read 20 pages".into(), days: vec![day.add(-3).key(), day.add(-2).key(), day.add(-1).key(), day.key()] },
        Habit { id: 2, name: "Walk outside".into(), days: vec![day.add(-2).key(), day.add(-1).key()] },
        Habit { id: 3, name: "Stretch 10 min".into(), days: vec![day.add(-4).key(), day.add(-3).key(), day.add(-2).key(), day.add(-1).key(), day.key()] },
    ];
    st.quick_notes = vec![
        QuickNote { id: 1, title: "Ideas".into(), body: "Compact Lumo bar with calm glass.\nButter-smooth springs, zero lag.".into(), updated: utc - 120 },
        QuickNote { id: 2, title: "Weekend up north".into(), body: "Leave before six, check the ferry schedule.".into(), updated: utc - 3600 },
        QuickNote { id: 3, title: "Books to find".into(), body: "The one about lighthouses.".into(), updated: utc - 86400 },
    ];
    st.active_note = Some(1);
    let ev = |t: &str, place: &str, d: i64, m: i64, len: i64| Event { title: t.into(), place: place.into(), start: day.add(d).at(m), end: day.add(d).at(m + len), all_day: false };
    st.events = vec![ev("Design review", "Small room", 0, 990, 45), ev("Dinner with Ola", "", 0, 1140, 90), ev("Dentist", "", 2, 600, 30), ev("Release day", "", 4, 540, 60)];
    st.own = vec![OwnEvent { title: "Call the bank".into(), start: day.at(17 * 60 + 30) }];
    let w = Weather {
        temp: 17.0,
        feels: 15.4,
        wind: 14.0,
        humidity: 62.0,
        sky: Sky::Partly,
        day: true,
        hours: (0..24).map(|i| (((16 + i) % 24) as u8, 17.0 - i as f32 * 0.4, if i % 5 == 3 { Sky::Rain } else { Sky::Partly }, i as f32 * 7.0 % 60.0)).collect(),
        days: (0..7).map(|i| (day.add(i), 6.0 + i as f32, 15.0 + (i % 3) as f32 * 2.0, [Sky::Partly, Sky::Rain, Sky::Clear][i as usize % 3])).collect(),
    };
    st.current_weather = Some(os::weather::CurrentWeather {
        town: "Kraków".into(),
        temp_c: w.temp,
        feels_c: w.feels,
        sky: w.sky,
        day: w.day,
        condition: os::weather::condition_label(w.sky),
        full: w.clone(),
    });
    st.weather = Some(w);
    let win = |label: &str, used, left, length| Window { label: label.into(), used, resets_at: utc + left, length };
    let plan = |id: &str, name: &str, maker: &str, windows, ago| Plan { id: id.into(), name: name.into(), maker: maker.into(), windows, seen: utc - ago, spare: 0 };
    st.accounts = vec![
        plan("antigravity", "Antigravity", "Antigravity", vec![win("", 42.0, 10_800, 18000), win("", 28.0, 5 * 86400, 7 * 86400)], 0),
        plan("claude", "Claude", "Claude", vec![win("", 58.0, 7200, 18000), win("", 34.0, 4 * 86400, 7 * 86400)], 0),
        plan("codex", "Codex", "Codex", vec![win("", 81.0, 9000, 18000), win("", 61.0, 2 * 86400, 7 * 86400)], 4000),
        plan("t3code", "T3 Code", "T3 Code", vec![win("", 24.0, 14_400, 18000)], 120),
    ];
    st.ai_status = os::agents::AiStatus {
        agents: vec![
            os::agents::AgentActivity {
                provider: os::agents::Provider::Antigravity,
                id: "antigravity".into(),
                name: "Antigravity".into(),
                installed: true,
                running: true,
                working: true,
                active_count: 2,
                last_active: utc - 2,
                plan: st.accounts.first().cloned(),
            },
            os::agents::AgentActivity {
                provider: os::agents::Provider::Claude,
                id: "claude".into(),
                name: "Claude".into(),
                installed: true,
                running: true,
                working: false,
                active_count: 0,
                last_active: utc - 180,
                plan: st.accounts.get(1).cloned(),
            },
            os::agents::AgentActivity {
                provider: os::agents::Provider::Codex,
                id: "codex".into(),
                name: "Codex".into(),
                installed: true,
                running: false,
                working: false,
                active_count: 0,
                last_active: utc - 4000,
                plan: st.accounts.get(2).cloned(),
            },
            os::agents::AgentActivity {
                provider: os::agents::Provider::T3Code,
                id: "t3code".into(),
                name: "T3 Code".into(),
                installed: true,
                running: true,
                working: false,
                active_count: 0,
                last_active: utc - 120,
                plan: st.accounts.get(3).cloned(),
            },
        ],
        any_working: true,
        plans: st.accounts.clone(),
    };
    st.found = crate::jobs::Found { t3: Some(2), claude: true, ..Default::default() };
    st.github = (0..200).map(|i| (day.add(i - 199), [0, 2, 1, 3, 4, 0, 1][(i * i) as usize % 7], (i * i) as u32 % 7 * 2)).map(|(d, l, n)| (d, l, if l == 0 { 0 } else { n.max(1) })).collect();
    for d in 0..7 {
        for (i, a) in ids.iter().enumerate().take(5) {
            st.screen.add(day.add(-d), a, 900 * (5 - i as i64) + d * 700);
        }
    }
    st.recent = vec![("notepad.exe".into(), r"C:\Windows\notepad.exe".into()), ("win.ini".into(), r"C:\Windows\win.ini".into())];
    st.wallpapers = os::wallpaper::choices(12);
    st.towns = vec![];
    st
}

fn demo_call() -> LiveCall {
    LiveCall {
        info: lumo_core::live::CallInfo {
            key: "demo:xbox-party".into(),
            app: "Xbox Party Chat Host".into(),
            detail: "In party".into(),
            kind: lumo_core::live::CallKind::Party,
            color: rgb(0x22c55e),
            camera: false,
        },
        activity: os::privacy::Activity {
            key: "demo:xbox-party".into(),
            icon_key: "Microsoft.XboxGamingOverlay".into(),
            pid: 0,
            exe: String::new(),
            aumid: "Microsoft.XboxGamingOverlay".into(),
            name: "Xbox Party Chat Host".into(),
            kind: os::privacy::ActivityKind::Party,
            camera: false,
            screen: false,
        },
        started: Instant::now() - Duration::from_secs(40),
        dismissed: false,
        demo_until: None,
    }
}

fn demo_recording() -> LiveCall {
    LiveCall {
        info: lumo_core::live::CallInfo {
            key: "demo:recording".into(),
            app: "Snipping Tool".into(),
            detail: "Recording screen".into(),
            kind: lumo_core::live::CallKind::Recording,
            color: rgb(0xef4444),
            camera: false,
        },
        activity: os::privacy::Activity {
            key: "demo:recording".into(),
            icon_key: "Microsoft.ScreenSketch_8wekyb3d8bbwe!App".into(),
            pid: 0,
            exe: String::new(),
            aumid: "Microsoft.ScreenSketch_8wekyb3d8bbwe!App".into(),
            name: "Snipping Tool".into(),
            kind: os::privacy::ActivityKind::Recording,
            camera: false,
            screen: true,
        },
        started: Instant::now() - Duration::from_secs(14),
        dismissed: false,
        demo_until: None,
    }
}

fn populate_demo_tray(st: &mut State) {
    for (id, label, mem_mb) in [
        ("Microsoft.Windows.Explorer", "Explorer", 94u64),
        (r"C:\Windows\System32\notepad.exe", "Notepad", 38),
        (r"C:\Windows\System32\Taskmgr.exe", "Task Manager", 128),
        ("MSEdge", "Microsoft Edge", 312),
        (r"C:\Windows\System32\SnippingTool.exe", "Snipping Tool", 64),
        (r"C:\Windows\System32\mstsc.exe", "Remote Desktop", 45),
    ] {
        if let Some(p) = crate::icons::load(id, None) {
            let i = st.tray.len();
            st.icons.borrow_mut().insert(format!("tray:{i}"), Some(Bitmap::new(p.w, p.h, p.bgra.clone())));
            let mut icon = os::tray::Icon::default();
            icon.tip = label.into();
            icon.pin_key = id.into();
            icon.image = Some(Arc::new(p));
            st.tray.push(icon);
            st.background.push(os::tray::BackgroundItem {
                tray_index: i,
                pid: 1000 + i as u32,
                exe: id.into(),
                name: label.into(),
                memory: mem_mb << 20,
            });
        }
    }
}

fn populate_demo_mail(st: &mut State, setup: bool) {
    let utc = os::util::now();
    st.cfg.feeds.mail = if setup {
        vec![]
    } else {
        vec![lumo_core::config::MailAccountCfg {
            email: "ada@gmail.com".into(),
            host: "imap.gmail.com".into(),
            port: 993,
            provider: "gmail".into(),
        }]
    };
    st.mail.setup = setup;
    st.mail.provider = Some(os::mail::Provider::Gmail);
    if !setup {
        let inbox = vec![
            os::mail::Message {
                uid: 101,
                account: "ada@gmail.com".into(),
                from_name: "GitHub".into(),
                from_email: "notifications@github.com".into(),
                subject: "Pull request #42 merged cleanly".into(),
                snippet: "All workspace checks and visual renders passed.".into(),
                at: utc - 1400,
                unread: true,
                starred: true,
                folder: os::mail::MailFolder::Inbox,
            },
            os::mail::Message {
                uid: 102,
                account: "ada@gmail.com".into(),
                from_name: "Maya Chen".into(),
                from_email: "maya@studio.dev".into(),
                subject: "Lunch at 12:30?".into(),
                snippet: "Still good for the cafe near the harbour?".into(),
                at: utc - 5200,
                unread: true,
                starred: false,
                folder: os::mail::MailFolder::Inbox,
            },
            os::mail::Message {
                uid: 103,
                account: "ada@gmail.com".into(),
                from_name: "Fastmail".into(),
                from_email: "billing@fastmail.com".into(),
                subject: "Monthly receipt".into(),
                snippet: "Thank you for renewing your account.".into(),
                at: utc - 92_000,
                unread: false,
                starred: false,
                folder: os::mail::MailFolder::Inbox,
            },
        ];
        let starred: Vec<_> = inbox.iter().filter(|m| m.starred).cloned().map(|mut m| {
            m.folder = os::mail::MailFolder::Starred;
            m
        }).collect();
        let sent = vec![os::mail::Message {
            uid: 201,
            account: "ada@gmail.com".into(),
            from_name: "Ada Nowak".into(),
            from_email: "ada@gmail.com".into(),
            subject: "Re: Design review notes".into(),
            snippet: "Attached the latest Lumo dark and light renders.".into(),
            at: utc - 3200,
            unread: false,
            starred: false,
            folder: os::mail::MailFolder::Sent,
        }];
        let archive = vec![os::mail::Message {
            uid: 301,
            account: "ada@gmail.com".into(),
            from_name: "Rust Weekly".into(),
            from_email: "news@rust-lang.org".into(),
            subject: "This Week in Rust #612".into(),
            snippet: "Release announcements, performance tips, and community crates.".into(),
            at: utc - 180_000,
            unread: false,
            starred: false,
            folder: os::mail::MailFolder::Archive,
        }];
        st.mail.folder = os::mail::MailFolder::Inbox;
        st.mail.set_folder_messages(os::mail::MailFolder::Inbox, inbox);
        st.mail.set_folder_messages(os::mail::MailFolder::Starred, starred);
        st.mail.set_folder_messages(os::mail::MailFolder::Sent, sent);
        st.mail.set_folder_messages(os::mail::MailFolder::Archive, archive);
        st.mail.set_folder_messages(os::mail::MailFolder::Trash, vec![]);
        st.mail.total_inbox = 18;
    }
}

fn seed_demo_ai_accounts(st: &mut State) {
    use lumo_core::config::{AiAccount, AiAuthKind, AiProvider};
    let utc = os::util::now();
    st.cfg.ai.show_island = true;
    st.cfg.ai.connections = vec![
        AiAccount {
            id: "ai:antigravity:main".into(),
            provider: AiProvider::Antigravity,
            label: "Antigravity".into(),
            handle: "ada@studio.dev".into(),
            auth: AiAuthKind::LocalAuto,
            endpoint: String::new(),
            enabled: true,
        },
        AiAccount {
            id: "ai:claude:work".into(),
            provider: AiProvider::Claude,
            label: "Claude Work".into(),
            handle: "ada@work.io".into(),
            auth: AiAuthKind::ApiKey,
            endpoint: String::new(),
            enabled: true,
        },
        AiAccount {
            id: "ai:codex:dev".into(),
            provider: AiProvider::Codex,
            label: "Codex".into(),
            handle: "ada@openai.com".into(),
            auth: AiAuthKind::LocalAuto,
            endpoint: String::new(),
            enabled: true,
        },
        AiAccount {
            id: "ai:copilot:personal".into(),
            provider: AiProvider::Copilot,
            label: "GitHub Copilot".into(),
            handle: "@adanowak".into(),
            auth: AiAuthKind::GitHubDevice,
            endpoint: String::new(),
            enabled: true,
        },
    ];
    let mk_plan = |id: &str, name: &str, maker: &str, used: f32, hrs: i64| Plan {
        id: id.into(),
        name: name.into(),
        maker: maker.into(),
        windows: vec![Window { label: "5h".into(), used, resets_at: utc + hrs * 3600, length: 5 * 3600 }],
        seen: utc,
        spare: 0,
    };
    st.ai_accounts_status = vec![
        os::ai_accounts::AccountStatus {
            account_id: "ai:antigravity:main".into(),
            provider: AiProvider::Antigravity,
            label: "Antigravity".into(),
            handle: "ada@studio.dev".into(),
            installed: true,
            running: true,
            working: true,
            active_count: 2,
            plan: Some(mk_plan("ai:antigravity:main", "Antigravity", "Antigravity", 34.0, 3)),
            error: None,
        },
        os::ai_accounts::AccountStatus {
            account_id: "ai:claude:work".into(),
            provider: AiProvider::Claude,
            label: "Claude Work".into(),
            handle: "ada@work.io".into(),
            installed: true,
            running: true,
            working: false,
            active_count: 0,
            plan: Some(mk_plan("ai:claude:work", "Claude Work", "Claude", 62.0, 2)),
            error: None,
        },
        os::ai_accounts::AccountStatus {
            account_id: "ai:codex:dev".into(),
            provider: AiProvider::Codex,
            label: "Codex".into(),
            handle: "ada@openai.com".into(),
            installed: true,
            running: true,
            working: false,
            active_count: 0,
            plan: Some(mk_plan("ai:codex:dev", "Codex", "Codex", 28.0, 4)),
            error: None,
        },
        os::ai_accounts::AccountStatus {
            account_id: "ai:copilot:personal".into(),
            provider: AiProvider::Copilot,
            label: "GitHub Copilot".into(),
            handle: "@adanowak".into(),
            installed: true,
            running: false,
            working: false,
            active_count: 0,
            plan: Some(mk_plan("ai:copilot:personal", "GitHub Copilot", "Copilot", 18.0, 120)),
            error: None,
        },
    ];
    st.ai_any_working = true;
}

fn seed_demo_vault(st: &mut State, unlocked: bool) {
    use lumo_core::config::{VaultAccount, VaultAuthKind, VaultProvider};
    st.cfg.vault.accounts = vec![
        VaultAccount {
            id: "vault:bw:work".into(),
            provider: VaultProvider::Bitwarden,
            label: "Work Bitwarden".into(),
            email: "ada@work.io".into(),
            server_url: "https://vault.bitwarden.com".into(),
            auth: VaultAuthKind::BitwardenPassword,
            enabled: true,
        },
        VaultAccount {
            id: "vault:proton:personal".into(),
            provider: VaultProvider::ProtonPass,
            label: "Personal Proton".into(),
            email: "ada@proton.me".into(),
            server_url: String::new(),
            auth: VaultAuthKind::ProtonPassCli,
            enabled: true,
        },
    ];
    st.vault.proton_cli_available = true;
    st.vault.unlocked = unlocked;
    st.vault.items = if unlocked {
        vec![
            os::vault::VaultItem {
                id: "bw-1".into(),
                account_id: "vault:bw:work".into(),
                provider: os::vault::VaultProvider::Bitwarden,
                name: "GitHub".into(),
                username: "ada@work.io".into(),
                password: "demo-secret-value".into(),
                totp_secret: Some("JBSWY3DPEHPK3PXP".into()),
                uris: vec!["https://github.com".into()],
                notes: String::new(),
                favorite: true,
            },
            os::vault::VaultItem {
                id: "pp-1".into(),
                account_id: "vault:proton:personal".into(),
                provider: os::vault::VaultProvider::ProtonPass,
                name: "Cloudflare".into(),
                username: "ada@proton.me".into(),
                password: "demo-secret-value-2".into(),
                totp_secret: Some("JBSWY3DPEHPK3PXQ".into()),
                uris: vec!["https://dash.cloudflare.com".into()],
                notes: String::new(),
                favorite: true,
            },
            os::vault::VaultItem {
                id: "bw-2".into(),
                account_id: "vault:bw:work".into(),
                provider: os::vault::VaultProvider::Bitwarden,
                name: "Linear".into(),
                username: "ada@work.io".into(),
                password: "demo-secret-value-3".into(),
                totp_secret: None,
                uris: vec!["https://linear.app".into()],
                notes: String::new(),
                favorite: false,
            },
        ]
    } else {
        Vec::new()
    };
}

fn seed_demo_voice(st: &mut State, page: VoicePage, tab: VoiceTab) {
    st.cfg.voice.enabled = true;
    let preset = match tab {
        VoiceTab::Tone => "broadcast-warm",
        VoiceTab::Effects => "fun-radio",
        VoiceTab::Dynamics => "clean-studio",
    };
    st.cfg.voice.active_preset = preset.into();
    let _ = st.cfg.voice.select_preset(preset);
    if tab == VoiceTab::Effects {
        st.cfg.voice.dsp.ping_pong_on = true;
    }
    st.cfg.voice.input_device = "mic:realtek".into();
    st.cfg.voice.out_a1_device = "out:speakers".into();
    st.cfg.voice.out_b1_device = "virt:coda-mic".into();
    st.cfg.voice.send_a1 = true;
    st.cfg.voice.send_b1 = true;
    st.cfg.voice.monitor_gain = 0.72;
    st.cfg.voice.input_gain_db = 2.5;
    st.cfg.voice.routed_app = Some("Spotify.exe".into());
    st.cfg.voice.routed_app_gain = 0.68;
    st.cfg.voice.app_send_b1 = true;
    st.voice.page = page;
    st.voice.section = tab;
    st.voice.meters = os::voice::VoiceMeters {
        in_db: -18.4,
        out_db: -13.8,
        gr_db: -3.2,
        gate_open: true,
        running: true,
        routed_app_active: true,
        ptt_active: false,
        bus_active: [true, false, true, false],
    };
    st.voice.devices = vec![
        os::voice::AudioDevice { id: "mic:realtek".into(), name: "Microphone (Realtek(R) Audio)".into(), is_input: true, is_default: true, is_virtual: false },
        os::voice::AudioDevice { id: "mic:shure-mv7".into(), name: "Shure MV7 USB Mic".into(), is_input: true, is_default: false, is_virtual: false },
        os::voice::AudioDevice { id: "virt:coda-mic".into(), name: "Coda Virtual Mic".into(), is_input: false, is_default: false, is_virtual: true },
        os::voice::AudioDevice { id: "virt:vb-cable".into(), name: "CABLE Input (VB-Audio Virtual Cable)".into(), is_input: false, is_default: false, is_virtual: true },
        os::voice::AudioDevice { id: "out:speakers".into(), name: "Speakers (Realtek(R) Audio)".into(), is_input: false, is_default: true, is_virtual: false },
        os::voice::AudioDevice { id: "out:sony-wh1000".into(), name: "Sony WH-1000XM5".into(), is_input: false, is_default: false, is_virtual: false },
    ];
    st.voice.routable_apps = vec![
        os::voice::RoutableApp { pid: 4120, exe: "Spotify.exe".into(), name: "Spotify".into(), active: true },
        os::voice::RoutableApp { pid: 5210, exe: "brave.exe".into(), name: "Brave".into(), active: true },
        os::voice::RoutableApp { pid: 6330, exe: "Discord.exe".into(), name: "Discord".into(), active: false },
    ];
}

fn seed_demo_disk(st: &mut State, mode: DiskMode) {
    use os::disk::{CleanupKind, CleanupTarget, DiskBreakdown, StorageCategoryKind as K, StorageDivision};
    const GB: u64 = 1024 * 1024 * 1024;
    const MB: u64 = 1024 * 1024;
    st.disk_mode = mode;
    st.disk_reveal.set(1.0);
    st.disk_breakdown = Some(DiskBreakdown {
        drive_label: "C:\\".into(),
        total_bytes: 953 * GB,
        used_bytes: 657 * GB,
        free_bytes: 296 * GB,
        divisions: vec![
            StorageDivision { kind: K::Apps, label: K::Apps.label().into(), bytes: 188 * GB, color_hex: K::Apps.color_hex() },
            StorageDivision { kind: K::MediaGames, label: K::MediaGames.label().into(), bytes: 214 * GB, color_hex: K::MediaGames.color_hex() },
            StorageDivision { kind: K::System, label: K::System.label().into(), bytes: 112 * GB, color_hex: K::System.color_hex() },
            StorageDivision { kind: K::DownloadsDocs, label: K::DownloadsDocs.label().into(), bytes: 86 * GB, color_hex: K::DownloadsDocs.color_hex() },
            StorageDivision { kind: K::CachesTemp, label: K::CachesTemp.label().into(), bytes: 18 * GB, color_hex: K::CachesTemp.color_hex() },
            StorageDivision { kind: K::RecycleBin, label: K::RecycleBin.label().into(), bytes: 4 * GB, color_hex: K::RecycleBin.color_hex() },
            StorageDivision { kind: K::Other, label: K::Other.label().into(), bytes: 35 * GB, color_hex: K::Other.color_hex() },
            StorageDivision { kind: K::Free, label: K::Free.label().into(), bytes: 296 * GB, color_hex: K::Free.color_hex() },
        ],
    });
    let mk = |kind: CleanupKind, bytes: u64, files: u64| CleanupTarget {
        id: kind.id().into(),
        kind,
        label: kind.label().into(),
        bytes,
        file_count: files,
        default_checked: kind.default_checked(),
        deep: kind.is_deep(),
    };
    st.disk_targets = vec![
        mk(CleanupKind::UserTemp, 642 * MB, 318),
        mk(CleanupKind::WindowsTemp, 215 * MB, 94),
        mk(CleanupKind::RecycleBin, 1_420 * MB, 26),
        mk(CleanupKind::BrowserCaches, 890 * MB, 1420),
        mk(CleanupKind::ShaderCache, 412 * MB, 68),
        mk(CleanupKind::ThumbnailCache, 118 * MB, 22),
        mk(CleanupKind::CrashDumps, 284 * MB, 7),
        mk(CleanupKind::DeliveryOpt, 530 * MB, 19),
        mk(CleanupKind::WindowsUpdate, 2_480 * MB, 64),
        mk(CleanupKind::AppCaches, 1_640 * MB, 2150),
        mk(CleanupKind::DevCaches, 3_120 * MB, 4820),
        mk(CleanupKind::WindowsLogs, 420 * MB, 88),
        mk(CleanupKind::OldInstallers, 1_960 * MB, 11),
    ];
    st.disk_target_selected = st.disk_targets.iter().filter(|t| t.default_checked).map(|t| t.id.clone()).collect();
    st.disk_selected = st.disk_targets.iter().filter(|t| t.default_checked).map(|t| t.kind).collect();
}
