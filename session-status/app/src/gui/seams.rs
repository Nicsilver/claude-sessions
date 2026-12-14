//! Hooks that let scripted runs drive the GUI without touching other programs or the registry.
//! Compiled only with the `ui-test` feature, so the shipped binary contains none of it.
//!
//! With CLAUDE_SESSIONS_ACTION_LOG set to a file path, the actions that reach outside the process
//! (focusing or closing terminals, opening sessions, the autostart switch) are appended to that file
//! as `<action> <detail>` instead of being performed.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Appends a line to the action log; false when no log is configured (the action runs for real).
pub fn log(action: &str, detail: &str) -> bool {
    let Some(path) = std::env::var_os("CLAUDE_SESSIONS_ACTION_LOG") else {
        return false;
    };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{action} {detail}");
    }
    true
}

/// Launch at login as the settings pane sees it while the seam is active: starts from
/// CLAUDE_SESSIONS_AUTOSTART (on/off, default off), then follows what the pane saved.
static AUTOSTART: AtomicBool = AtomicBool::new(false);
static AUTOSTART_INIT: AtomicBool = AtomicBool::new(false);

pub fn autostart() -> Option<bool> {
    std::env::var_os("CLAUDE_SESSIONS_ACTION_LOG")?;
    if !AUTOSTART_INIT.swap(true, Ordering::SeqCst) {
        let on = std::env::var("CLAUDE_SESSIONS_AUTOSTART").is_ok_and(|v| v == "on");
        AUTOSTART.store(on, Ordering::SeqCst);
    }
    Some(AUTOSTART.load(Ordering::SeqCst))
}

/// True when the change was only logged.
pub fn set_autostart(on: bool) -> bool {
    if !log("autostart", if on { "on" } else { "off" }) {
        return false;
    }
    let _ = autostart();
    AUTOSTART.store(on, Ordering::SeqCst);
    true
}

/// Window redraws, for measuring what repaints while nothing visible changes.
static REDRAWS: AtomicU32 = AtomicU32::new(0);

pub fn count_redraw() {
    REDRAWS.fetch_add(1, Ordering::Relaxed);
}

/// Logs the running redraw total every 10 seconds when CLAUDE_SESSIONS_REDRAW_LOG is set.
pub fn start_redraw_log() {
    let Some(path) = std::env::var_os("CLAUDE_SESSIONS_REDRAW_LOG") else {
        return;
    };
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(10),
        move || {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(f, "{}", REDRAWS.load(Ordering::Relaxed));
            }
        },
    );
    std::mem::forget(timer);
}
