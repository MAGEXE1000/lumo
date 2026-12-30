//! Caffeine — Keep Awake via Win32 `SetThreadExecutionState`.
//!
//! Zero threads, zero timers, zero idle RAM: tells Windows power management to keep the system
//! and display awake while toggled on, and clears cleanly on toggle off or exit.
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

static AWAKE: AtomicBool = AtomicBool::new(false);

/// Enable or disable Caffeine (Keep Awake). Returns whether the Win32 call succeeded.
pub fn set_awake(on: bool) -> bool {
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    let prev = unsafe { SetThreadExecutionState(flags) };
    if prev.0 != 0 {
        AWAKE.store(on, Ordering::SeqCst);
        true
    } else {
        false
    }
}

/// Whether Caffeine (Keep Awake) is currently active in this process.
pub fn is_awake() -> bool {
    AWAKE.load(Ordering::SeqCst)
}

/// Guaranteed exit hook: releases execution-state override only if Caffeine was turned on.
pub fn release_if_awake() {
    if AWAKE.swap(false, Ordering::SeqCst) {
        unsafe {
            let _ = SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caffeine_toggles_and_releases_cleanly() {
        release_if_awake();
        assert!(!is_awake());
        assert!(set_awake(true));
        assert!(is_awake());
        assert!(set_awake(false));
        assert!(!is_awake());
        assert!(set_awake(true));
        release_if_awake();
        assert!(!is_awake());
    }
}
