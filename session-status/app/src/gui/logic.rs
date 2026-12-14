//! The GUI's decisions that need no window: auto-show/hide edges, monitor and position bounds,
//! tray badge and tooltip, tray-menu geometry, age/meta text. Kept free of Slint and Win32 so
//! they can be tested without a display.

use crate::{model, styles};
use std::collections::HashSet;

/// What counts as a "live" session for the tray badge and the auto-hide/auto-show toggles: a
/// session still in play. A finished one (idle/done) shouldn't hold the dashboard open or pop
/// it back up.
pub const LIVE_STATES: [&str; 3] = ["needs", "yourturn", "working"];

/// The slice of a heartbeat that auto-hide/auto-show react to.
#[derive(Default)]
pub struct Pulse {
    pub live: usize,
    /// Ids of the sessions currently asking for you, so a *new* one can be told from a standing one.
    pub needs: HashSet<String>,
}

impl Pulse {
    pub fn of(sessions: &[model::Sess]) -> Self {
        let now = model::now();
        let live: Vec<&model::Sess> = sessions
            .iter()
            .filter(|s| !s.muted(now) && LIVE_STATES.contains(&s.state.as_str()))
            .collect();
        Self {
            live: live.len(),
            needs: live
                .iter()
                .filter(|s| s.state == "needs")
                .map(|s| s.id.clone())
                .collect(),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Auto {
    Show,
    Hide,
    Nothing,
}

/// Both toggles are edge-triggered — they act on the heartbeat where something *changed*, never
/// on the standing level. That's what keeps them from fighting the user: hide the panel by hand
/// with sessions running and it stays hidden, because no transition has happened yet.
pub fn auto_action(prev: &Pulse, now: &Pulse, hide: bool, show: bool) -> Auto {
    // Show wins over hide: on a heartbeat where the last session goes quiet as another one
    // starts asking for you, surfacing it is the useful answer.
    if show {
        let appeared = prev.live == 0 && now.live > 0;
        let newly_needs = now.needs.difference(&prev.needs).next().is_some();
        if appeared || newly_needs {
            return Auto::Show;
        }
    }
    if hide && prev.live > 0 && now.live == 0 {
        return Auto::Hide;
    }
    Auto::Nothing
}

/// A monitor as x, y, width, height in physical pixels.
pub type Rect = (i32, i32, i32, i32);

/// Whether the window's top-left still lands on a connected monitor. Checked against the title
/// strip only: a position saved on a monitor that is now gone must not strand the panel where it
/// cannot be dragged back.
pub fn point_on_any(rects: &[Rect], x: i32, y: i32) -> bool {
    rects
        .iter()
        .any(|&(mx, my, mw, mh)| x >= mx && y >= my && x < mx + mw && y < my + mh)
}

/// Layout fingerprint, so a display sleeping or disconnecting can be told from a steady state.
pub fn monitor_fingerprint(rects: &[Rect]) -> String {
    let mut parts: Vec<String> = rects
        .iter()
        .map(|&(x, y, w, h)| format!("{x},{y},{w},{h}"))
        .collect();
    parts.sort();
    parts.join(";")
}

/// Corner placement: the 14px shadow gutter plus a 6px margin puts the visible panel 20px from the
/// edge, 26px from the top.
pub fn top_right(mon: Rect, scale: f64, win_w: i32) -> (i32, i32) {
    (
        mon.0 + mon.2 - win_w - (6.0 * scale) as i32,
        mon.1 + (26.0 * scale) as i32,
    )
}

// ---- tray ----

/// Counts of unmuted needs / yourturn / working sessions; the icon and tooltip derive from them.
pub fn tray_triple(sessions: &[model::Sess], now: f64) -> (usize, usize, usize) {
    let count = |st: &str| {
        sessions
            .iter()
            .filter(|s| s.mute_until <= now && s.state == st)
            .count()
    };
    (count("needs"), count("yourturn"), count("working"))
}

/// The state whose colour the badge takes, and how many sessions are in it.
pub fn tray_top((needs, yt, wk): (usize, usize, usize)) -> (&'static str, usize) {
    if needs > 0 {
        ("needs", needs)
    } else if yt > 0 {
        ("yourturn", yt)
    } else if wk > 0 {
        ("working", wk)
    } else {
        ("idle", 0)
    }
}

pub fn tooltip((needs, yt, wk): (usize, usize, usize)) -> String {
    let mut parts = Vec::new();
    if needs > 0 {
        parts.push(format!("{needs} need you"));
    }
    if yt > 0 {
        parts.push(format!("{yt} your turn"));
    }
    if wk > 0 {
        parts.push(format!("{wk} working"));
    }
    if parts.is_empty() {
        "Claude sessions — idle".into()
    } else {
        format!("Claude — {}", parts.join(", "))
    }
}

pub const BADGE_SIZE: u32 = 32;

/// A 32×32 RGBA badge: a filled disc in the state colour (small + dim when nothing is active).
pub fn badge_rgba(state: &str, count: usize) -> Vec<u8> {
    const W: u32 = BADGE_SIZE;
    let (r, g, b) = styles::rgb_for(state);
    let alpha_scale = if count == 0 { 0.6 } else { 1.0 };
    let rad = if count == 0 { 6.0f32 } else { 13.0 };
    let mut rgba = vec![0u8; (W * W * 4) as usize];
    for y in 0..W {
        for x in 0..W {
            let (dx, dy) = (x as f32 + 0.5 - 16.0, y as f32 + 0.5 - 16.0);
            let d = (dx * dx + dy * dy).sqrt();
            let cover = (rad + 1.0 - d).clamp(0.0, 1.0);
            let i = ((y * W + x) * 4) as usize;
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = (255.0 * cover * alpha_scale) as u8;
        }
    }
    rgba
}

// ---- tray menu geometry ----

/// Menu panel width; the window adds a 12px shadow gutter on each side.
pub const MENU_PANEL_W: f64 = 200.0;
pub const MENU_GUTTER: f64 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind {
    Item,
    Separator,
}

/// Vertical offsets (inside the panel's border box) of each entry, and the panel height. Items
/// are 29px with a 1px margin; separators are 1px with a 4px margin, and adjacent margins collapse
/// to the larger one, as in the CSS this reproduces.
pub fn menu_layout(kinds: &[MenuKind]) -> (Vec<f32>, f32) {
    let margin = |k: MenuKind| -> f32 {
        if k == MenuKind::Item {
            1.0
        } else {
            4.0
        }
    };
    let height = |k: MenuKind| -> f32 {
        if k == MenuKind::Item {
            29.0
        } else {
            1.0
        }
    };
    let mut ys = Vec::new();
    let mut y = 5.0; // 1px border + 4px padding
    let mut prev_margin = 0.0f32;
    for &k in kinds {
        let gap = margin(k).max(prev_margin);
        y += gap;
        ys.push(y);
        y += height(k);
        prev_margin = margin(k);
    }
    (ys, y + prev_margin + 5.0)
}

/// Where the tray menu window goes, in physical px. `click` is the tray click point, `mon` the
/// monitor holding it, `w`/`h` the window size. The panel's right edge (minus the gutter) lands at
/// the cursor and it opens upward, since the Windows tray sits at the bottom; if that pokes above
/// the monitor (a menu bar) it opens downward instead. Finally clamped onto the monitor.
pub fn menu_position(
    click: (f64, f64),
    mon: Option<Rect>,
    w: i32,
    h: i32,
    scale: f64,
) -> (i32, i32) {
    let (cx, cy) = click;
    let mut x = cx - w as f64 + MENU_GUTTER * scale;
    let mut y = cy - h as f64 + 8.0 * scale;
    if let Some((_, my, _, _)) = mon {
        if y < my as f64 {
            y = cy - 4.0 * scale;
        }
    }
    if let Some((mx, my, mw, mh)) = mon {
        x = x.max(mx as f64).min((mx + mw - w) as f64);
        y = y.max(my as f64).min((my + mh - h) as f64);
    }
    (x.round() as i32, y.round() as i32)
}

// ---- row text ----

/// "12s", "3m", "2h"; empty without a timestamp. Hours never roll over to days.
pub fn age_str(updated: f64, now: f64) -> String {
    if updated <= 0.0 {
        return String::new();
    }
    let s = (now - updated).floor().max(0.0) as i64;
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", s / 60)
    } else {
        format!("{}h", s / 3600)
    }
}

/// The right-hand text of a row: only the age, optionally behind "IDE · ", or the mute countdown.
pub fn meta_for(terminal: &str, updated: f64, mute_until: f64, now: f64) -> String {
    if mute_until > now {
        let mins = (((mute_until - now) / 60.0).ceil() as i64).max(1);
        return format!("muted · {mins}m");
    }
    let mut parts = Vec::new();
    if terminal == "jetbrains" {
        parts.push("IDE".to_string());
    }
    let age = age_str(updated, now);
    if !age.is_empty() {
        parts.push(age);
    }
    parts.join(" · ")
}

/// Height cap of the session list: whatever the work area leaves after the chrome, never below
/// 120. `work_h` is the work area height in logical px.
pub fn list_cap(work_h: f64) -> f64 {
    (work_h - 140.0).max(120.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pulse(live: usize, needs: &[&str]) -> Pulse {
        Pulse {
            live,
            needs: needs.iter().map(|s| s.to_string()).collect(),
        }
    }

    const BOTH: (bool, bool) = (true, true);

    // A laptop screen with an external monitor sitting to its left (negative x), the layout
    // that strands a remembered position once the external is unplugged.
    const SCREENS: [Rect; 2] = [(0, 0, 1512, 982), (-1920, -200, 1920, 1080)];

    #[test]
    fn remembered_position_is_kept_when_it_is_still_on_a_screen() {
        assert!(point_on_any(&SCREENS, 1200, 40));
        assert!(point_on_any(&SCREENS, -1800, 0));
    }

    #[test]
    fn remembered_position_is_dropped_when_its_monitor_is_gone() {
        assert!(!point_on_any(&SCREENS[..1], -1800, 0));
        assert!(!point_on_any(&SCREENS, 4000, 40));
        assert!(!point_on_any(&SCREENS, 1200, 2000));
    }

    #[test]
    fn monitor_bounds_are_half_open() {
        assert!(point_on_any(&SCREENS[..1], 0, 0));
        assert!(!point_on_any(&SCREENS[..1], 1512, 0));
        assert!(!point_on_any(&SCREENS[..1], 0, 982));
    }

    #[test]
    fn fingerprint_ignores_monitor_order() {
        let a = monitor_fingerprint(&SCREENS);
        let b = monitor_fingerprint(&[SCREENS[1], SCREENS[0]]);
        assert_eq!(a, b);
        assert_ne!(a, monitor_fingerprint(&SCREENS[..1]));
    }

    #[test]
    fn default_position_sits_20px_from_the_right_edge_and_26_from_the_top() {
        // 328px window, 14px gutter: the 300px panel ends 20px short of the edge.
        assert_eq!(top_right((0, 0, 1920, 1080), 1.0, 328), (1586, 26));
        assert_eq!(top_right((-1920, 10, 1920, 1080), 1.5, 492), (-501, 49));
    }

    #[test]
    fn shows_when_the_first_session_appears() {
        assert_eq!(
            auto_action(&pulse(0, &[]), &pulse(1, &[]), BOTH.0, BOTH.1),
            Auto::Show
        );
    }

    #[test]
    fn shows_when_a_session_newly_needs_you() {
        assert_eq!(
            auto_action(&pulse(2, &[]), &pulse(2, &["a"]), BOTH.0, BOTH.1),
            Auto::Show
        );
    }

    #[test]
    fn standing_needs_does_not_re_show() {
        assert_eq!(
            auto_action(&pulse(2, &["a"]), &pulse(2, &["a"]), BOTH.0, BOTH.1),
            Auto::Nothing
        );
    }

    #[test]
    fn steady_live_sessions_do_not_re_show() {
        assert_eq!(
            auto_action(&pulse(3, &[]), &pulse(3, &[]), BOTH.0, BOTH.1),
            Auto::Nothing
        );
    }

    #[test]
    fn hides_when_the_last_session_goes_quiet() {
        assert_eq!(
            auto_action(&pulse(1, &[]), &pulse(0, &[]), BOTH.0, BOTH.1),
            Auto::Hide
        );
    }

    #[test]
    fn stays_hidden_while_nothing_is_live() {
        assert_eq!(
            auto_action(&pulse(0, &[]), &pulse(0, &[]), BOTH.0, BOTH.1),
            Auto::Nothing
        );
    }

    #[test]
    fn a_different_session_needing_you_is_a_new_edge() {
        assert_eq!(
            auto_action(&pulse(2, &["a"]), &pulse(2, &["b"]), BOTH.0, BOTH.1),
            Auto::Show
        );
    }

    #[test]
    fn show_wins_when_one_session_ends_as_another_asks() {
        assert_eq!(
            auto_action(&pulse(1, &[]), &pulse(1, &["b"]), BOTH.0, BOTH.1),
            Auto::Show
        );
        assert_eq!(
            auto_action(&pulse(1, &["a"]), &pulse(1, &["b"]), true, true),
            Auto::Show
        );
    }

    #[test]
    fn hide_off_leaves_the_panel_up() {
        assert_eq!(
            auto_action(&pulse(1, &[]), &pulse(0, &[]), false, true),
            Auto::Nothing
        );
    }

    #[test]
    fn show_off_leaves_the_panel_hidden() {
        assert_eq!(
            auto_action(&pulse(0, &[]), &pulse(1, &["a"]), true, false),
            Auto::Nothing
        );
    }

    #[test]
    fn hide_alone_still_hides() {
        assert_eq!(
            auto_action(&pulse(1, &[]), &pulse(0, &[]), true, false),
            Auto::Hide
        );
    }

    #[test]
    fn show_alone_still_shows() {
        assert_eq!(
            auto_action(&pulse(0, &[]), &pulse(1, &[]), false, true),
            Auto::Show
        );
    }

    #[test]
    fn both_off_never_acts() {
        assert_eq!(
            auto_action(&pulse(0, &[]), &pulse(2, &["a"]), false, false),
            Auto::Nothing
        );
        assert_eq!(
            auto_action(&pulse(2, &["a"]), &pulse(0, &[]), false, false),
            Auto::Nothing
        );
    }

    fn sess(id: &str, state: &str, mute_until: f64) -> model::Sess {
        model::Sess {
            id: id.into(),
            topic: id.into(),
            state: state.into(),
            updated: 0.0,
            message: String::new(),
            terminal: "wt".into(),
            term_pid: 0,
            pid: 0,
            tab_title: String::new(),
            tty: String::new(),
            mute_until,
        }
    }

    #[test]
    fn pulse_counts_only_unmuted_live_sessions() {
        let future = model::now() + 3600.0;
        let sessions = vec![
            sess("a", "needs", 0.0),
            sess("b", "working", 0.0),
            sess("c", "yourturn", future),
            sess("d", "idle", 0.0),
            sess("e", "done", 0.0),
        ];
        let p = Pulse::of(&sessions);
        assert_eq!(p.live, 2);
        assert_eq!(p.needs, HashSet::from(["a".to_string()]));
    }

    #[test]
    fn tray_counts_skip_muted_sessions_and_ignore_done_and_idle() {
        let now = 1000.0;
        let sessions = vec![
            sess("a", "needs", 0.0),
            sess("b", "needs", now + 60.0),
            sess("c", "yourturn", 0.0),
            sess("d", "working", 0.0),
            sess("e", "working", 0.0),
            sess("f", "done", 0.0),
        ];
        assert_eq!(tray_triple(&sessions, now), (1, 1, 2));
    }

    #[test]
    fn badge_takes_the_most_urgent_state() {
        assert_eq!(tray_top((1, 2, 3)), ("needs", 1));
        assert_eq!(tray_top((0, 2, 3)), ("yourturn", 2));
        assert_eq!(tray_top((0, 0, 3)), ("working", 3));
        assert_eq!(tray_top((0, 0, 0)), ("idle", 0));
    }

    #[test]
    fn tooltip_lists_only_the_non_zero_counts() {
        assert_eq!(tooltip((0, 0, 0)), "Claude sessions — idle");
        assert_eq!(tooltip((2, 0, 1)), "Claude — 2 need you, 1 working");
        assert_eq!(
            tooltip((1, 1, 1)),
            "Claude — 1 need you, 1 your turn, 1 working"
        );
    }

    fn px(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * BADGE_SIZE + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    #[test]
    fn active_badge_is_a_big_opaque_disc_in_the_state_colour() {
        let b = badge_rgba("needs", 2);
        assert_eq!(b.len(), (BADGE_SIZE * BADGE_SIZE * 4) as usize);
        assert_eq!(px(&b, 16, 16), [0xFF, 0x45, 0x3A, 255]);
        assert_eq!(px(&b, 16, 5)[3], 255);
        assert_eq!(px(&b, 0, 0)[3], 0);
    }

    #[test]
    fn idle_badge_is_a_small_dim_disc() {
        let b = badge_rgba("idle", 0);
        assert_eq!(px(&b, 16, 16), [0x5A, 0x5A, 0x5E, 153]);
        assert_eq!(px(&b, 16, 6)[3], 0);
        assert_eq!(px(&b, 16, 11)[3], 153);
    }

    #[test]
    fn menu_layout_matches_the_css_box_model() {
        // 6 sessions, a separator, 3 actions, a separator, Quit: 327px panel (351px window).
        let mut kinds = vec![MenuKind::Item; 6];
        kinds.push(MenuKind::Separator);
        kinds.extend([MenuKind::Item; 3]);
        kinds.push(MenuKind::Separator);
        kinds.push(MenuKind::Item);
        let (ys, h) = menu_layout(&kinds);
        assert_eq!(h, 327.0);
        assert_eq!(ys[0], 6.0);
        assert_eq!(ys[1], 36.0);
        assert_eq!(
            (ys[5], ys[6], ys[7], ys[9], ys[10], ys[11]),
            (156.0, 189.0, 194.0, 254.0, 287.0, 292.0)
        );
    }

    #[test]
    fn menu_opens_up_and_left_of_the_cursor() {
        let mon = Some((0, 0, 1920, 1080));
        // Panel right edge (window right minus the gutter) on the cursor, bottom 8px below it.
        assert_eq!(
            menu_position((1800.0, 1050.0), mon, 224, 351, 1.0),
            (1588, 707)
        );
    }

    #[test]
    fn menu_opens_downward_when_it_would_leave_the_top_of_the_monitor() {
        let mon = Some((0, 0, 1920, 1080));
        assert_eq!(
            menu_position((1800.0, 100.0), mon, 224, 351, 1.0),
            (1588, 96)
        );
    }

    #[test]
    fn menu_is_clamped_onto_the_monitor() {
        let mon = Some((0, 0, 1920, 1080));
        assert_eq!(menu_position((50.0, 1070.0), mon, 224, 351, 1.0), (0, 727));
        assert_eq!(
            menu_position((1919.0, 1079.0), mon, 224, 351, 1.0),
            (1696, 729)
        );
        assert_eq!(menu_position((10.0, 5.0), mon, 224, 351, 2.0), (0, 0));
    }

    #[test]
    fn menu_scales_its_offsets_with_the_monitor() {
        let mon = Some((0, 0, 3840, 2160));
        assert_eq!(
            menu_position((3000.0, 2000.0), mon, 448, 702, 2.0),
            (2576, 1314)
        );
    }

    #[test]
    fn age_counts_seconds_then_minutes_then_hours() {
        assert_eq!(age_str(0.0, 100.0), "");
        assert_eq!(age_str(100.0, 112.9), "12s");
        assert_eq!(age_str(100.0, 160.0), "1m");
        assert_eq!(age_str(100.0, 100.0 + 3599.0), "59m");
        assert_eq!(age_str(100.0, 100.0 + 3600.0), "1h");
        assert_eq!(age_str(100.0, 100.0 + 86400.0 * 3.0), "72h");
        assert_eq!(age_str(200.0, 100.0), "0s");
    }

    #[test]
    fn meta_is_only_the_age_with_an_optional_ide_prefix() {
        assert_eq!(meta_for("wt", 100.0, 0.0, 141.0), "41s");
        assert_eq!(meta_for("jetbrains", 100.0, 0.0, 160.0), "IDE · 1m");
        assert_eq!(meta_for("jetbrains", 0.0, 0.0, 160.0), "IDE");
        assert_eq!(meta_for("wt", 0.0, 0.0, 160.0), "");
    }

    #[test]
    fn a_muted_row_shows_the_rounded_up_countdown_instead() {
        assert_eq!(
            meta_for("wt", 100.0, 1000.0 + 2520.0, 1000.0),
            "muted · 42m"
        );
        assert_eq!(meta_for("jetbrains", 100.0, 1000.5, 1000.0), "muted · 1m");
        assert_eq!(meta_for("wt", 100.0, 1000.0, 1000.0), "15m");
    }

    #[test]
    fn the_list_cap_never_drops_below_120() {
        assert_eq!(list_cap(1040.0), 900.0);
        assert_eq!(list_cap(200.0), 120.0);
    }
}
