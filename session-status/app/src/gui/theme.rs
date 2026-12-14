//! Per-state colours for both themes. The chrome colours live in ui/theme.slint; only what varies
//! per session state is computed here because it is passed into each row.

use slint::Color;

type Rgb = (u8, u8, u8);

struct Palette {
    /// Bars, chip dots, tray-menu dots and tinted names: needs, yourturn, working, done, idle.
    c: [Rgb; 5],
    /// Row glow colour (kept vivid in the light theme so the wash reads as a tint, not mud).
    g: [Rgb; 5],
    active_glow_alpha: u8,
    idle_glow_alpha: u8,
    tint_names: bool,
}

const DARK: Palette = Palette {
    c: [
        (255, 69, 58),
        (255, 214, 10),
        (52, 199, 89),
        (142, 142, 147),
        (90, 90, 94),
    ],
    g: [
        (255, 69, 58),
        (255, 214, 10),
        (52, 199, 89),
        (142, 142, 147),
        (90, 90, 94),
    ],
    active_glow_alpha: 56,
    idle_glow_alpha: 17,
    tint_names: true,
};

const LIGHT: Palette = Palette {
    c: [
        (215, 0, 21),
        (240, 160, 0),
        (30, 125, 58),
        (110, 110, 115),
        (142, 142, 147),
    ],
    g: [
        (255, 69, 58),
        (255, 204, 0),
        (52, 199, 89),
        (142, 142, 147),
        (174, 174, 178),
    ],
    active_glow_alpha: 36,
    idle_glow_alpha: 13,
    tint_names: false,
};

/// Unknown states (e.g. "?") use the idle colours.
fn index(state: &str) -> usize {
    match state {
        "needs" => 0,
        "yourturn" => 1,
        "working" => 2,
        "done" => 3,
        _ => 4,
    }
}

pub fn is_active(state: &str) -> bool {
    matches!(state, "needs" | "yourturn" | "working")
}

fn palette(dark: bool) -> &'static Palette {
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

fn color((r, g, b): Rgb) -> Color {
    Color::from_rgb_u8(r, g, b)
}

pub fn bar(dark: bool, state: &str) -> Color {
    color(palette(dark).c[index(state)])
}

/// The row glow and the same colour fully transparent: the gradient's transparent stop must share
/// the glow's RGB or the wash would pass through grey.
pub fn glow(dark: bool, state: &str) -> (Color, Color) {
    let p = palette(dark);
    let (r, g, b) = p.g[index(state)];
    let a = if is_active(state) {
        p.active_glow_alpha
    } else {
        p.idle_glow_alpha
    };
    (
        Color::from_argb_u8(a, r, g, b),
        Color::from_argb_u8(0, r, g, b),
    )
}

/// Active session names take the state colour in the dark theme only.
pub fn tints_names(dark: bool) -> bool {
    palette(dark).tint_names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_theme_never_tints_names_and_uses_amber() {
        assert!(tints_names(true));
        assert!(!tints_names(false));
        assert_eq!(bar(false, "yourturn"), Color::from_rgb_u8(240, 160, 0));
    }

    #[test]
    fn unknown_states_use_the_idle_colours() {
        assert_eq!(bar(true, "?"), bar(true, "idle"));
        assert_eq!(glow(false, "?"), glow(false, "idle"));
    }

    #[test]
    fn glow_alpha_follows_whether_the_state_is_active() {
        assert_eq!(glow(true, "needs").0.alpha(), 56);
        assert_eq!(glow(true, "done").0.alpha(), 17);
        assert_eq!(glow(false, "working").0.alpha(), 36);
        assert_eq!(glow(false, "idle").0.alpha(), 13);
        assert_eq!(glow(true, "needs").1.alpha(), 0);
    }
}
