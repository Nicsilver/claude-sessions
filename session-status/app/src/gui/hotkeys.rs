//! Accelerator strings from config.json ("CmdOrCtrl+Alt+J", "Control+Alt+KeyJ", "Super+Shift+F5")
//! turned into global hotkeys.

use global_hotkey::hotkey::HotKey;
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
}
