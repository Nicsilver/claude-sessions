//! Accelerator strings from config.json ("CmdOrCtrl+Alt+J", "Control+Alt+KeyJ", "Super+Shift+F5")
//! turned into global hotkeys.

use global_hotkey::hotkey::HotKey;
use slint::winit_030::winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use std::str::FromStr;

/// CmdOrCtrl is the cross-platform spelling the defaults use; the parser only knows the concrete
/// modifiers.
fn concrete(accel: &str) -> String {
    let cmd = if cfg!(target_os = "macos") {
        "Super"
    } else {
        "Control"
    };
    accel
        .split('+')
        .map(|tok| match tok.trim().to_ascii_lowercase().as_str() {
            "cmdorctrl" | "cmdorcontrol" | "commandorctrl" | "commandorcontrol" => cmd.to_string(),
            _ => tok.trim().to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

pub fn parse(accel: &str) -> Result<HotKey, String> {
    HotKey::from_str(&concrete(accel)).map_err(|e| e.to_string())
}

/// What one key press does to a hotkey field that is recording.
#[derive(Debug, PartialEq)]
pub enum Capture {
    /// Not a usable combo yet: lone modifiers, a key without a modifier, an unnamed key.
    Wait,
    Cancel,
    Bound(String),
}

/// Modifiers in the order Control, Alt, Shift, Super, then the physical key (layout independent),
/// falling back to the uppercase character when the platform reports no code. winit's key code
/// names are the DOM `code` names the strings have always used ("KeyJ", "Digit1", "F5").
pub fn capture(mods: ModifiersState, physical: PhysicalKey, logical: &Key) -> Capture {
    if matches!(logical, Key::Named(NamedKey::Escape)) {
        return Capture::Cancel;
    }
    let lone = matches!(
        logical,
        Key::Dead(_)
            | Key::Named(
                NamedKey::Control
                    | NamedKey::Alt
                    | NamedKey::AltGraph
                    | NamedKey::Shift
                    | NamedKey::Meta
                    | NamedKey::Super
                    | NamedKey::CapsLock
                    | NamedKey::NumLock
                    | NamedKey::ScrollLock
            )
    );
    let code = match physical {
        PhysicalKey::Code(c) => Some(format!("{c:?}")),
        PhysicalKey::Unidentified(_) => None,
    };
    let modifier_code = code.as_deref().is_some_and(|c| {
        matches!(
            c,
            "ControlLeft"
                | "ControlRight"
                | "AltLeft"
                | "AltRight"
                | "ShiftLeft"
                | "ShiftRight"
                | "SuperLeft"
                | "SuperRight"
                | "Meta"
        )
    });
    if lone || modifier_code {
        return Capture::Wait;
    }
    let mut parts: Vec<String> = Vec::new();
    for (on, name) in [
        (mods.control_key(), "Control"),
        (mods.alt_key(), "Alt"),
        (mods.shift_key(), "Shift"),
        (mods.super_key(), "Super"),
    ] {
        if on {
            parts.push(name.into());
        }
    }
    if parts.is_empty() {
        return Capture::Wait;
    }
    let token = code.or_else(|| match logical {
        Key::Character(c) if c.chars().count() == 1 => Some(c.to_uppercase()),
        _ => None,
    });
    let Some(token) = token else {
        return Capture::Wait;
    };
    parts.push(token);
    Capture::Bound(parts.join("+"))
}

fn code_label(code: &str) -> String {
    if let Some(rest) = code.strip_prefix("Key") {
        return rest.into();
    }
    if let Some(rest) = code.strip_prefix("Digit") {
        return rest.into();
    }
    if let Some(rest) = code.strip_prefix("Numpad") {
        return format!("Num{rest}");
    }
    match code {
        "Backquote" => "`",
        "Minus" => "-",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Space" => "Space",
        other => other,
    }
    .into()
}

fn mod_label(m: &str) -> &str {
    if cfg!(target_os = "macos") {
        match m {
            "Control" => "\u{2303}",
            "Alt" => "\u{2325}",
            "Shift" => "\u{21E7}",
            "Super" | "CmdOrCtrl" | "CommandOrControl" => "\u{2318}",
            o => o,
        }
    } else {
        match m {
            "Control" | "CmdOrCtrl" | "CommandOrControl" => "Ctrl",
            "Super" => WIN_LOGO,
            o => o,
        }
    }
}

/// Stands for the Windows logo, which the UI font has no glyph for; the UI draws it.
pub const WIN_LOGO: &str = "\u{229E}";

/// The text a field shows for a stored accelerator, split around the Windows logo when it has
/// one: (text before, has logo, text after). Without a logo everything is in the first part.
pub fn label(accel: &str) -> (String, bool, String) {
    if accel.is_empty() {
        return ("\u{2014}".into(), false, String::new());
    }
    let mut parts: Vec<&str> = accel.split('+').collect();
    let key = code_label(parts.pop().unwrap_or(""));
    let sep = if cfg!(target_os = "macos") { "" } else { "+" };
    let mut items: Vec<String> = parts
        .into_iter()
        .map(|m| mod_label(m).to_string())
        .collect();
    items.push(key);
    match items.iter().position(|i| i == WIN_LOGO) {
        Some(i) => (
            if i == 0 {
                String::new()
            } else {
                format!("{}{sep}", items[..i].join(sep))
            },
            true,
            format!("{sep}{}", items[i + 1..].join(sep)),
        ),
        None => (items.join(sep), false, String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use global_hotkey::hotkey::{Code, Modifiers};

    #[test]
    fn the_default_strings_parse() {
        let hk = parse("CmdOrCtrl+Alt+J").unwrap();
        let expected = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyJ);
        if cfg!(target_os = "macos") {
            assert_ne!(hk.id(), 0);
        } else {
            assert_eq!(hk.id(), expected.id());
        }
    }

    #[test]
    fn strings_the_options_pane_records_parse() {
        let a = parse("Control+Alt+KeyJ").unwrap();
        assert_eq!(
            a.id(),
            HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyJ).id()
        );
        let b = parse("Super+Shift+F5").unwrap();
        assert_eq!(
            b.id(),
            HotKey::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::F5).id()
        );
        assert!(parse("Control+Shift+Digit1").is_ok());
        assert!(parse("Alt+Numpad5").is_ok());
    }

    #[test]
    fn garbage_does_not_parse() {
        assert!(parse("Ctrl+Alt+NotAKey").is_err());
    }

    use slint::winit_030::winit::keyboard::KeyCode;

    fn mods(c: bool, a: bool, s: bool, w: bool) -> ModifiersState {
        let mut m = ModifiersState::empty();
        m.set(ModifiersState::CONTROL, c);
        m.set(ModifiersState::ALT, a);
        m.set(ModifiersState::SHIFT, s);
        m.set(ModifiersState::SUPER, w);
        m
    }

    fn chr(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn a_combo_is_recorded_as_modifiers_then_the_physical_key() {
        let got = capture(
            mods(true, true, false, false),
            PhysicalKey::Code(KeyCode::KeyJ),
            &chr("j"),
        );
        assert_eq!(got, Capture::Bound("Control+Alt+KeyJ".into()));
        let got = capture(
            mods(false, false, true, true),
            PhysicalKey::Code(KeyCode::F5),
            &Key::Named(NamedKey::F5),
        );
        assert_eq!(got, Capture::Bound("Shift+Super+F5".into()));
    }

    #[test]
    fn lone_modifiers_and_bare_keys_keep_waiting_and_escape_cancels() {
        let ctrl = capture(
            mods(true, false, false, false),
            PhysicalKey::Code(KeyCode::ControlLeft),
            &Key::Named(NamedKey::Control),
        );
        assert_eq!(ctrl, Capture::Wait);
        let bare = capture(
            ModifiersState::empty(),
            PhysicalKey::Code(KeyCode::KeyJ),
            &chr("j"),
        );
        assert_eq!(bare, Capture::Wait);
        let caps = capture(
            mods(true, false, false, false),
            PhysicalKey::Code(KeyCode::CapsLock),
            &Key::Named(NamedKey::CapsLock),
        );
        assert_eq!(caps, Capture::Wait);
        let esc = capture(
            ModifiersState::empty(),
            PhysicalKey::Code(KeyCode::Escape),
            &Key::Named(NamedKey::Escape),
        );
        assert_eq!(esc, Capture::Cancel);
    }

    #[test]
    fn every_recordable_key_name_is_accepted_by_the_hotkey_parser() {
        let keys = [
            KeyCode::KeyA,
            KeyCode::KeyZ,
            KeyCode::Digit0,
            KeyCode::Digit9,
            KeyCode::F1,
            KeyCode::F12,
            KeyCode::F24,
            KeyCode::Numpad5,
            KeyCode::NumpadAdd,
            KeyCode::Backquote,
            KeyCode::Minus,
            KeyCode::Equal,
            KeyCode::BracketLeft,
            KeyCode::BracketRight,
            KeyCode::Backslash,
            KeyCode::Semicolon,
            KeyCode::Quote,
            KeyCode::Comma,
            KeyCode::Period,
            KeyCode::Slash,
            KeyCode::Space,
            KeyCode::ArrowUp,
            KeyCode::Enter,
            KeyCode::Tab,
            KeyCode::Home,
            KeyCode::PageDown,
            KeyCode::Insert,
        ];
        for k in keys {
            let got = capture(
                mods(true, true, false, false),
                PhysicalKey::Code(k),
                &Key::Named(NamedKey::Space),
            );
            let Capture::Bound(s) = got else {
                panic!("{k:?} not bound")
            };
            assert!(parse(&s).is_ok(), "{s} does not parse");
        }
    }

    #[test]
    fn stored_bindings_are_shown_the_way_the_browser_build_showed_them() {
        if cfg!(target_os = "macos") {
            return;
        }
        let plain = |t: &str| (t.to_string(), false, String::new());
        assert_eq!(label("Control+Alt+KeyJ"), plain("Ctrl+Alt+J"));
        assert_eq!(label("CmdOrCtrl+Alt+N"), plain("Ctrl+Alt+N"));
        assert_eq!(label("Control+Shift+Digit1"), plain("Ctrl+Shift+1"));
        assert_eq!(label("Alt+Numpad5"), plain("Alt+Num5"));
        assert_eq!(label("Control+Slash"), plain("Ctrl+/"));
        assert_eq!(label("Control+Backslash"), plain("Ctrl+\\"));
        assert_eq!(label("Control+Space"), plain("Ctrl+Space"));
        assert_eq!(label("Alt+ArrowUp"), plain("Alt+ArrowUp"));
        assert_eq!(label(""), plain("\u{2014}"));
        assert_eq!(
            label("Shift+Super+F5"),
            ("Shift+".to_string(), true, "+F5".to_string())
        );
    }
}
