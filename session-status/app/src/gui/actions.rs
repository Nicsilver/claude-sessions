//! What a click does outside the window: focus, close or open terminals, spawn the AI labeler.
//! Each runs on its own thread because the terminal layer can sleep between focus and keystrokes.
//!
//! With CLAUDE_SESSIONS_ACTION_LOG set to a file path, the actions that touch other programs are
//! appended to that file as `<action> <id>` instead of being performed, so the GUI can be driven
//! in tests without focusing or closing real terminal tabs.

use crate::{model, terminals};
use std::io::Write;

fn logged(action: &str, id: &str) -> bool {
    let Some(path) = std::env::var_os("CLAUDE_SESSIONS_ACTION_LOG") else {
        return false;
    };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{action} {id}");
    }
    true
}

/// They take the session id and re-load state, so the UI never carries terminal internals.
fn with_session(id: String, f: impl Fn(&model::Sess) + Send + 'static) {
    std::thread::spawn(move || {
        if let Some(s) = model::load().into_iter().find(|s| s.id == id) {
            f(&s);
        }
    });
}

pub fn jump(id: &str) {
    if !logged("jump", id) {
        with_session(id.to_string(), terminals::focus);
    }
}

pub fn close(id: &str) {
    if !logged("close", id) {
        with_session(id.to_string(), terminals::close);
    }
}

/// Jump to the first unmuted session — model::load() already sorts needs > your-turn > working,
/// newest first. Returns false when there is nothing to jump to.
pub fn jump_to_top() -> bool {
    let sessions = model::load();
    let now = model::now();
    match sessions.iter().find(|s| !s.muted(now)) {
        Some(s) => {
            if !logged("jump", &s.id) {
                let s = s.clone();
                std::thread::spawn(move || terminals::focus(&s));
            }
            true
        }
        None => false,
    }
}

/// Open a new Claude session in the configured terminal. Shared by the `+` button, the tray menu
/// and the new-session global hotkey.
pub fn new_session() {
    if logged("new_session", "-") {
        return;
    }
    let (target, cmds) = (
        super::config::new_session_terminal(),
        super::config::new_session_cmds(),
    );
    std::thread::spawn(move || {
        terminals::new_session(&target, &cmds);
        #[cfg(target_os = "macos")]
        if terminals::take_accessibility_denied() {
            offer_accessibility();
        }
    });
}

/// Shift-click → have the AI labeler name this session from its transcript. Detached like the
/// recorder's spawn: the model call takes seconds and the refresh loop shows the result.
pub fn ai_rename(id: &str) {
    if logged("ai_rename", id) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = std::process::Command::new(exe)
        .args(["ai-label", id, "--force"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Terminal.app has no scriptable "new tab", so we click the menu item for it — which macOS
/// refuses until the app is trusted for Accessibility. Explained once, then never again: the
/// fallback (a new window) is what the widget always did, so this is an offer, not an error.
#[cfg(target_os = "macos")]
fn offer_accessibility() {
    if super::config::accessibility_asked() {
        return;
    }
    super::config::set_accessibility_asked();
    let open = super::winapi::confirm(
        "claude-sessions \u{2014} open new sessions in a tab?",
        concat!(
            "Terminal.app offers no way to script a new tab, so Claude Sessions opens one from ",
            "its Shell menu for you \u{2014} which macOS only allows for apps trusted for ",
            "Accessibility.\n\nUntil then, new sessions open in a new window instead.\n\n",
            "To switch to tabs: open Privacy & Security \u{203a} Accessibility, add Claude ",
            "Sessions, then quit and reopen it.",
        ),
        "Open Accessibility settings",
        "Keep using windows",
    );
    if open {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
            .spawn();
    }
}

/// Startup offer, once per launch: the marker block in CLAUDE.md was written by an older
/// version of the convention (e.g. before the ◐ background-wait glyph), so the states it
/// produces no longer match what this build's recorder reads. Only fires for users who already
/// opted in — a *missing* block stays opt-in via the tray menu, exactly as before.
pub fn offer_marker_upgrade() {
    use crate::install;
    if install::marker_status() != install::MarkerStatus::Outdated {
        return;
    }
    std::thread::spawn(|| {
        let update = super::winapi::confirm(
            "claude-sessions \u{2014} turn markers changed",
            "This version changed the turn-marker instruction Claude follows:\n\
             \u{25D0} now marks a turn that ended while waiting on background work (builds, agents, \
             watchers), so those sessions stay green instead of turning yellow.\n\n\
             Your ~/.claude/CLAUDE.md still has the old block. Replace it now?\n\
             (A timestamped backup is saved next to it.)",
            "Update CLAUDE.md",
            "Later",
        );
        if update {
            let _ = install::sync_claude_md_markers();
        }
    });
}
