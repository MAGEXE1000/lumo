//! Single-instance lock and in-process taskbar safety net.
//!
//! Lumo runs as a single `lumo.exe` process in Task Manager — no second watchdog process is
//! ever spawned. Taskbar restoration is protected on every exit path: normal shutdown (`App::leave`),
//! `WM_ENDSESSION`, `Ctrl+C` / console close / logoff (`SetConsoleCtrlHandler`), process `atexit`,
//! unhandled native exceptions (`SetUnhandledExceptionFilter`), Rust panic unwind in `main`, and
//! crash recovery via `taskbar::give_back` on next startup.
use smooth_platform::{taskbar, util};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Once;
use std::time::Duration;
use windows::core::{BOOL, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::Threading::*;

/// What a program that has panicked ends with.
pub const PANIC: u32 = 101;

/// Handle of the single-instance mutex owned by this process (0 when not held).
static MUTEX: AtomicIsize = AtomicIsize::new(0);
/// Whether this process is actively replacing the Windows taskbar and must restore it on exit.
static ARMED: AtomicBool = AtomicBool::new(false);
static INSTALLED: Once = Once::new();

extern "C" {
    fn atexit(cb: extern "C" fn()) -> std::ffi::c_int;
}

#[link(name = "kernel32")]
extern "system" {
    fn SetUnhandledExceptionFilter(filter: Option<unsafe extern "system" fn(*const c_void) -> i32>) -> *mut c_void;
}

/// Synchronously restore the Windows taskbar if this process hid it and no replacement took over.
pub fn cleanup_now() {
    if ARMED.swap(false, Ordering::SeqCst) && taskbar::hidden() {
        taskbar::restore();
    }
}

extern "C" fn on_atexit() {
    cleanup_now();
}

unsafe extern "system" fn on_ctrl(_ctrl_type: u32) -> BOOL {
    cleanup_now();
    // Return FALSE so default termination proceeds immediately after restoring the taskbar.
    BOOL(0)
}

unsafe extern "system" fn on_unhandled_exception(_info: *const c_void) -> i32 {
    cleanup_now();
    // EXCEPTION_CONTINUE_SEARCH (0): allow Windows crash handling after taskbar restoration.
    0
}

/// Arm in-process crash, signal, and exit taskbar restoration without spawning a second process.
pub fn start() {
    ARMED.store(true, Ordering::SeqCst);
    INSTALLED.call_once(|| unsafe {
        let _ = SetConsoleCtrlHandler(Some(on_ctrl), true);
        let _ = SetUnhandledExceptionFilter(Some(on_unhandled_exception));
        atexit(on_atexit);
    });
}

/// Disarm the in-process guard once normal shutdown has already restored the taskbar.
#[allow(dead_code)]
pub fn disarm() {
    ARMED.store(false, Ordering::SeqCst);
}

/// Legacy `--guard` entry point kept for compatibility with older launchers: never spawns a
/// duplicate process; if `pid` is already gone and no instance is running, restores the taskbar.
pub fn detach(pid: u32) {
    if (pid == 0 || ended(pid, Duration::from_millis(200))) && !running() {
        taskbar::restore();
    }
}

/// Legacy `--watch` entry point kept for compatibility: never stays resident as a second process.
pub fn watch(pid: u32) {
    detach(pid);
}

/// Each data folder has its own instance.
fn name() -> HSTRING {
    let id = util::data_dir()
        .to_string_lossy()
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    HSTRING::from(format!("Local\\LumoShell-{id:016x}"))
}

fn running() -> bool {
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name()).map(|m| CloseHandle(m)).is_ok() }
}

/// `true` when this is the only instance using this data folder.
/// Idempotent within the same process.
pub fn alone() -> bool {
    if MUTEX.load(Ordering::Acquire) != 0 {
        return true;
    }
    unsafe {
        let Ok(m) = CreateMutexW(None, false, &name()) else { return false };
        // Kept open until the process ends, but not if it belongs to somebody else: it would outlive them.
        let ours = GetLastError() != ERROR_ALREADY_EXISTS;
        if ours {
            if MUTEX.compare_exchange(0, m.0 as isize, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                let _ = CloseHandle(m);
            }
        } else {
            let _ = CloseHandle(m);
        }
        ours
    }
}

/// Wait for a process to end, but not for longer than that.
pub fn ended(pid: u32, time: Duration) -> bool {
    if pid == 0 {
        return true;
    }
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let gone = WaitForSingleObject(p, time.as_millis().min(u32::MAX as u128) as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(p);
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ended_returns_true_for_zero_or_invalid_pid() {
        assert!(ended(0, Duration::from_millis(10)));
        assert!(ended(u32::MAX - 3, Duration::from_millis(10)));
    }

    #[test]
    fn start_arms_without_spawning_and_disarm_clears() {
        start();
        assert!(ARMED.load(Ordering::SeqCst));
        disarm();
        assert!(!ARMED.load(Ordering::SeqCst));
    }
}
