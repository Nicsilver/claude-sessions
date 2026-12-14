//! config.json in ~/.claude/session-status/: read fresh on each use, written read-modify-write so
//! keys this module does not know (the AI-label settings the recorder reads) survive.

use crate::{paths, selfinstall, terminals};
use serde_json::{json, Value};

fn load() -> Value {
    paths::load_json(&paths::config_path())
}

fn str_of(key: &str, default: &str) -> String {
    load()
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default)
        .to_string()
}

fn bool_of(key: &str, default: bool) -> bool {
    load().get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// Read-modify-write config.json, creating it (and its directory) when missing.
pub fn write(edit: impl FnOnce(&mut Value)) {
    let path = paths::config_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut root = paths::load_json(&path);
    if !root.is_object() {
        root = json!({});
    }
    edit(&mut root);
    let _ = std::fs::write(
        &path,
        serde_json::to_string_pretty(&root).unwrap_or_default(),
    );
}

// Independent by design (either, both or neither). Auto-hide defaults off — a dashboard that
// disappears on its own is a surprise you have to learn. Auto-show defaults on — surfacing a
// session that wants you is the widget's whole job.
pub fn auto_hide() -> bool {
    bool_of("auto_hide", false)
}

pub fn auto_show() -> bool {
    bool_of("auto_show", true)
}

/// (auto_hide, auto_show) from one read of the file.
pub fn auto_flags() -> (bool, bool) {
    let cfg = load();
    let flag = |key: &str, default: bool| cfg.get(key).and_then(Value::as_bool).unwrap_or(default);
    (flag("auto_hide", false), flag("auto_show", true))
}

/// Dashboard + tray-menu theme: "system" (follow the OS), "dark" or "light".
pub fn theme() -> String {
    str_of("theme", "system")
}

// CmdOrCtrl maps to ⌘ on mac and Ctrl on Windows/Linux.
pub const DEFAULT_HOTKEY_JUMP: &str = "CmdOrCtrl+Alt+J";
pub const DEFAULT_HOTKEY_NEW: &str = "CmdOrCtrl+Alt+N";

pub fn hotkey_jump() -> String {
    str_of("hotkey_jump", DEFAULT_HOTKEY_JUMP)
}

pub fn hotkey_new() -> String {
    str_of("hotkey_new", DEFAULT_HOTKEY_NEW)
}

/// Which terminal `+` opens new sessions in; defaults to the platform's first adapter.
pub fn new_session_terminal() -> String {
    let default = terminals::spawn_targets().first().map_or("", |(id, _)| id);
    str_of("new_session_terminal", default)
}

fn new_session_cmd_raw() -> String {
    str_of("new_session_cmd", "claude")
}

/// The configured launch command(s), one per line — typed into the new tab in order.
pub fn new_session_cmds() -> Vec<String> {
    split_cmds(&new_session_cmd_raw())
}

fn split_cmds(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

pub fn saved_position() -> Option<(i32, i32)> {
    let cfg = load();
    let pos = cfg.get("window_pos")?;
    Some((
        pos.get("x")?.as_i64()? as i32,
        pos.get("y")?.as_i64()? as i32,
    ))
}

pub fn save_position(x: i32, y: i32) {
    write(|root| root["window_pos"] = json!({ "x": x, "y": y }));
}

#[cfg(target_os = "macos")]
pub fn accessibility_asked() -> bool {
    bool_of("accessibility_asked", false)
}

#[cfg(target_os = "macos")]
pub fn set_accessibility_asked() {
    write(|root| root["accessibility_asked"] = json!(true));
}

/// What the options pane edits.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub new_session_cmd: String,
    pub new_session_terminal: String,
    pub theme: String,
    pub hotkey_jump: String,
    pub hotkey_new: String,
    pub auto_hide: bool,
    pub auto_show: bool,
    pub autostart: bool,
}

pub fn load_options() -> Options {
    Options {
        new_session_cmd: new_session_cmd_raw(),
        new_session_terminal: new_session_terminal(),
        theme: theme(),
        hotkey_jump: hotkey_jump(),
        hotkey_new: hotkey_new(),
        auto_hide: auto_hide(),
        auto_show: auto_show(),
        autostart: autostart_enabled(),
    }
}

/// Writes the seven config keys and moves launch-at-login only when the switch actually changed.
/// Re-registering the hotkeys is the caller's job.
pub fn save_options(o: &Options) {
    write(|root| {
        root["new_session_cmd"] = json!(o.new_session_cmd.trim());
        root["new_session_terminal"] = json!(o.new_session_terminal.trim());
        root["theme"] = json!(o.theme.trim());
        root["hotkey_jump"] = json!(o.hotkey_jump.trim());
        root["hotkey_new"] = json!(o.hotkey_new.trim());
        root["auto_hide"] = json!(o.auto_hide);
        root["auto_show"] = json!(o.auto_show);
    });
    if o.autostart != autostart_enabled() {
        set_autostart(o.autostart);
    }
}

fn autolaunch() -> Option<auto_launch::AutoLaunch> {
    selfinstall::autolaunch(&std::env::current_exe().ok()?)
}

/// OS state (HKCU Run / login item), not stored in config.json.
pub fn autostart_enabled() -> bool {
    #[cfg(feature = "ui-test")]
    if let Some(on) = super::seams::autostart() {
        return on;
    }
    autolaunch().is_some_and(|a| a.is_enabled().unwrap_or(false))
}

fn set_autostart(on: bool) {
    #[cfg(feature = "ui-test")]
    if super::seams::set_autostart(on) {
        return;
    }
    if let Some(a) = autolaunch() {
        let _ = if on { a.enable() } else { a.disable() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_commands_are_split_by_line_trimmed_and_blanks_dropped() {
        assert_eq!(
            split_cmds("  prog \n\n c\r\n   \nclaude"),
            vec!["prog", "c", "claude"]
        );
        assert!(split_cmds("  \n ").is_empty());
    }
}
