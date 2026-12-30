//! Dragging something from the File Shelf or Clipboard into another program. Windows runs OLE
//! `DoDragDrop` in a loop of its own until the mouse button is released. Running it on a worker
//! thread with `AttachThreadInput` keeps our UI thread alive so the floating GPU preview card
//! glides smoothly at 120Hz.
use crate::jobs::{Link, Msg};
use lumo_platform::drag::{self, DragOutcome};
use lumo_platform::util::{cursor, thread};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};

/// What is being dragged out of Lumo into another application.
pub enum Load {
    Files(Vec<PathBuf>),
    Text(String),
}

/// One of ours is under way, so our own windows do not accept it back as a drop.
pub static OURS: AtomicBool = AtomicBool::new(false);

/// Begin an OLE drag-out while the primary mouse button is down. Posts `Msg::Taken(bool)` on
/// completion; returns `false` if the worker could not be started.
pub fn start(link: &Link, load: Load) -> bool {
    let link = link.clone();
    let ui = unsafe { GetCurrentThreadId() };
    OURS.store(true, Relaxed);
    let eyes = link.clone();
    let run = move || {
        let me = unsafe { GetCurrentThreadId() };
        // Sharing input state with the UI thread lets this worker take over the active drag cleanly.
        let shared = unsafe { AttachThreadInput(me, ui, true).as_bool() };
        let outcome = unsafe {
            let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
            if GetAsyncKeyState(button.0 as i32) >= 0 {
                DragOutcome::Cancelled
            } else {
                match &load {
                    Load::Files(paths) => drag::start_file_drag(paths),
                    Load::Text(text) => drag::start_text_drag(text),
                }
            }
        };
        if shared {
            unsafe {
                let _ = AttachThreadInput(me, ui, false);
            }
        }
        OURS.store(false, Relaxed);
        let accepted = matches!(outcome, DragOutcome::Copied | DragOutcome::Moved | DragOutcome::Linked);
        link.send(Msg::Taken(accepted));
    };
    let ok = std::thread::Builder::new().name("drag".into()).spawn(run).is_ok();
    if ok {
        thread("pointer", move || watch(&eyes));
    } else {
        OURS.store(false, Relaxed);
    }
    ok
}

/// Report cursor motion once per DWM frame while an OLE drag-out is active so our GPU floating
/// card glides cleanly even over apps that do not emit drag-over notifications.
fn watch(link: &Link) {
    let mut was = None;
    while OURS.load(Relaxed) {
        if unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(Duration::from_millis(8));
        }
        let at = Some(cursor());
        if at != was {
            was = at;
            link.send(Msg::Dragged);
        }
    }
}
