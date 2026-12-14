//! The always-on-top floating dashboard and its tray icon, drawn with Slint on the CPU Skia
//! renderer. Layout lives in ui/*.slint; this module is the shell: window placement, tray, the
//! 1.5s heartbeat, hotkeys, and the handlers the UI calls.
//!
//! Everything UI-related runs on the main thread. Only the heartbeat's file reads run on a worker,
//! which hands each result to the main thread with `invoke_from_event_loop`.

mod actions;
mod config;
mod hotkeys;
mod logic;
#[cfg(feature = "ui-test")]
mod seams;
mod theme;
mod winapi;

use crate::{install, model, terminals};
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use logic::{MenuKind, Pulse, Rect};
use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use slint::{
    CloseRequestResponse, ComponentHandle, Model, ModelRc, PhysicalPosition, SharedString, Timer,
    TimerMode, VecModel,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::keyboard::ModifiersState;

slint::include_modules!();

const HEARTBEAT: Duration = Duration::from_millis(1500);
/// How long a right-clicked row stays hidden while waiting for the close to be confirmed.
const CLOSE_GRACE: Duration = Duration::from_millis(4000);
/// A monitor change means the OS has likely moved the window; positions are not trusted for this long.
const SAVE_SUPPRESS: Duration = Duration::from_secs(6);
const WINDOW_W: f64 = 328.0;

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn with_app(f: impl FnOnce(&Rc<App>)) {
    if let Some(app) = APP.with(|a| a.borrow().clone()) {
        f(&app);
    }
}

fn with_app_value<R>(f: impl FnOnce(&Rc<App>) -> R) -> Option<R> {
    APP.with(|a| a.borrow().clone()).map(|app| f(&app))
}

#[derive(Clone, Copy)]
enum Hk {
    Jump,
    New,
}

struct Hotkeys {
    mgr: GlobalHotKeyManager,
    bound: Vec<(HotKey, Hk)>,
}

struct TrayState {
    icon: TrayIcon,
    cache: Option<(usize, usize, usize)>,
}

struct State {
    sessions: Vec<model::Sess>,
    /// The sessions changed while the panel was hidden; the next show draws them.
    dirty: bool,
    /// Optimistically closed rows: id -> grace timer.
    pending_close: HashMap<String, Timer>,
    renaming: Option<String>,
    settings_open: bool,
    theme_mode: String,
    dark: bool,
    prev_pulse: Pulse,
    last_monitors: Option<Vec<Rect>>,
    /// Where config.json says the panel was left, so a beat does not parse the file to compare.
    saved_pos: Option<(i32, i32)>,
    save_suppressed_until: Option<Instant>,
    /// Wall clock of the last beat and beats since the last transparency re-arm.
    rearm_clock: (Option<std::time::SystemTime>, u32),
}

struct App {
    dash: Dashboard,
    menu: Menu,
    rows: Rc<VecModel<RowVM>>,
    chips: Rc<VecModel<ChipVM>>,
    menu_rows: Rc<VecModel<MenuRowVM>>,
    s: RefCell<State>,
    tick: Timer,
    tray: RefCell<Option<TrayState>>,
    hotkeys: RefCell<Option<Hotkeys>>,
    menu_opened_at: Cell<Option<Instant>>,
    menu_focused: Cell<bool>,
    mods: Cell<ModifiersState>,
}

pub fn run() -> Result<(), String> {
    // First-run: wire the Claude Code hooks so simply launching the exe is enough.
    if !install::already_installed() {
        let _ = install::run(true);
    }

    #[cfg(target_os = "macos")]
    winapi::prevent_app_nap();

    let selector = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(
            if cfg!(target_os = "macos") {
                "skia"
            } else {
                "skia-software"
            }
            .into(),
        );
    // Menu-bar-only app: no Dock icon, no app switcher entry.
    #[cfg(target_os = "macos")]
    let selector = {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        let mut builder =
            winit::event_loop::EventLoop::<slint::winit_030::SlintEvent>::with_user_event();
        builder.with_activation_policy(ActivationPolicy::Accessory);
        selector.with_winit_event_loop_builder(builder)
    };
    selector
        // Windows are created inactive and out of the taskbar; the first show must not take focus.
        .with_winit_window_attributes_hook(|attrs| {
            #[cfg(windows)]
            let attrs = {
                use winit::platform::windows::WindowAttributesExtWindows;
                attrs.with_skip_taskbar(true)
            };
            // The panels draw their own shadow; macOS would add a second one traced around it.
            #[cfg(target_os = "macos")]
            let attrs = {
                use winit::platform::macos::WindowAttributesExtMacOS;
                attrs.with_has_shadow(false)
            };
            attrs.with_active(false)
        })
        .select()
        .map_err(|e| e.to_string())?;

    let app = App::new()?;
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    app.connect();
    #[cfg(feature = "ui-test")]
    {
        seams::start_redraw_log();
        app.dash
            .set_force_alt(std::env::var_os("CLAUDE_SESSIONS_FORCE_ALT").is_some());
        app.dash
            .set_force_shift(std::env::var_os("CLAUDE_SESSIONS_FORCE_SHIFT").is_some());
        // The tray's click message is only delivered for an icon the shell has registered, which a
        // scripted run cannot count on; this opens the menu the way the click handler does.
        if let Some((x, y)) = std::env::var("CLAUDE_SESSIONS_OPEN_MENU")
            .ok()
            .and_then(|v| {
                v.split_once(',')
                    .map(|(a, b)| (a.parse::<f64>(), b.parse::<f64>()))
            })
            .and_then(|(a, b)| Some((a.ok()?, b.ok()?)))
        {
            Timer::single_shot(Duration::from_millis(800), move || {
                with_app(|a| a.open_menu(x, y));
            });
        }
    }

    app.apply_theme(&config::theme());
    // tray-icon on macOS needs the event loop to be running when the icon is created.
    #[cfg(target_os = "macos")]
    Timer::single_shot(Duration::ZERO, || with_app(|a| a.install_tray()));
    #[cfg(not(target_os = "macos"))]
    app.install_tray();
    app.install_hotkeys();
    app.register_hotkeys();

    // Auto-hide is a level check exactly once, at startup: launching at login with nothing
    // running should go straight to the tray rather than flash the panel.
    let startup = Pulse::of(&model::load());
    let hidden_at_start = config::auto_hide() && startup.live == 0;
    app.s.borrow_mut().prev_pulse = startup;
    if !hidden_at_start {
        app.show_dashboard(false);
    }

    // Once the panel exists, so the dialog can be owned by it.
    Timer::single_shot(Duration::from_millis(500), || {
        with_app(|a| {
            let w = a.dash.window();
            let parent = w.is_visible().then(|| winapi::native_handle(w)).flatten();
            actions::offer_marker_upgrade(parent);
        });
    });

    std::thread::spawn(|| loop {
        let sessions = model::load();
        let (hide, show) = config::auto_flags();
        let sent = slint::invoke_from_event_loop(move || {
            with_app(|a| a.on_beat(sessions, hide, show));
        });
        if sent.is_err() {
            break;
        }
        std::thread::sleep(HEARTBEAT);
    });

    let result = slint::run_event_loop_until_quit().map_err(|e| e.to_string());
    // Dropping the tray icon removes it from the notification area.
    app.tray.borrow_mut().take();
    APP.with(|a| a.borrow_mut().take());
    result
}

/// Brings `model` to `new` with the fewest row changes, so rows that did not change keep their
/// hover state and are not repainted. Rows are matched by `id`.
fn sync_model<T: Clone + PartialEq + 'static>(
    m: &VecModel<T>,
    new: Vec<T>,
    id: impl Fn(&T) -> String,
) {
    let mut j = 0;
    while j < new.len() {
        if j < m.row_count() {
            let cur = m.row_data(j).unwrap();
            if id(&cur) == id(&new[j]) {
                if cur != new[j] {
                    m.set_row_data(j, new[j].clone());
                }
                j += 1;
                continue;
            }
            let later = (j + 1..m.row_count()).any(|k| id(&m.row_data(k).unwrap()) == id(&new[j]));
            if later {
                m.remove(j);
            } else {
                m.insert(j, new[j].clone());
                j += 1;
            }
        } else {
            m.push(new[j].clone());
            j += 1;
        }
    }
    while m.row_count() > new.len() {
        m.remove(new.len());
    }
}

fn resolve_dark(mode: &str) -> bool {
    match mode {
        "system" => winapi::system_is_dark().unwrap_or(true),
        m => m == "dark",
    }
}

fn monitor_at(mons: &[winapi::Monitor], x: i32, y: i32) -> Option<winapi::Monitor> {
    mons.iter()
        .find(|m| logic::point_on_any(&[m.rect], x, y))
        .copied()
}

fn rects(mons: &[winapi::Monitor]) -> Vec<Rect> {
    mons.iter().map(|m| m.rect).collect()
}

impl App {
    fn new() -> Result<Rc<App>, String> {
        let dash = Dashboard::new().map_err(|e| e.to_string())?;
        let menu = Menu::new().map_err(|e| e.to_string())?;
        let rows = Rc::new(VecModel::<RowVM>::default());
        let chips = Rc::new(VecModel::<ChipVM>::default());
        let menu_rows = Rc::new(VecModel::<MenuRowVM>::default());
        dash.set_rows(ModelRc::from(rows.clone()));
        dash.set_chips(ModelRc::from(chips.clone()));
        menu.set_rows(ModelRc::from(menu_rows.clone()));
        Ok(Rc::new(App {
            dash,
            menu,
            rows,
            chips,
            menu_rows,
            s: RefCell::new(State {
                sessions: Vec::new(),
                dirty: false,
                pending_close: HashMap::new(),
                renaming: None,
                settings_open: false,
                theme_mode: "system".into(),
                dark: true,
                prev_pulse: Pulse::default(),
                last_monitors: None,
                saved_pos: config::saved_position(),
                save_suppressed_until: None,
                rearm_clock: (None, 0),
            }),
            tick: Timer::default(),
            tray: RefCell::new(None),
            hotkeys: RefCell::new(None),
            menu_opened_at: Cell::new(None),
            menu_focused: Cell::new(false),
            mods: Cell::new(ModifiersState::empty()),
        }))
    }

    fn connect(&self) {
        let d = &self.dash;
        d.on_pressed(|| with_app(|a| a.commit_rename()));
        d.on_row_activated(|id, alt, shift| {
            with_app(|a| a.row_activated(id.as_str(), alt, shift));
        });
        d.on_row_middle(|id| {
            with_app(|a| {
                model::toggle_mute(id.as_str());
                a.refresh();
            });
        });
        d.on_row_right(|id| with_app(|a| a.close_optimistically(id.as_str())));
        d.on_rename_done(|id, ok| with_app(|a| a.finish_rename(id.as_str(), ok)));
        d.on_close_clicked(|| with_app(|a| a.hide_dashboard()));
        d.on_plus_clicked(actions::new_session);
        d.on_gear_clicked(|| with_app(|a| a.gear_clicked()));
        d.on_drag_requested(|| {
            with_app(|a| {
                a.dash.window().with_winit_window(|w| {
                    let _ = w.drag_window();
                });
            });
        });
        d.on_settings_save(|| with_app(|a| a.settings_save()));
        d.on_settings_cancel(|| with_app(|a| a.set_settings_open(false)));
        // Alt-F4 and friends hide to the tray; only the tray menu quits.
        d.window().on_close_requested(|| {
            with_app(|a| a.hide_dashboard());
            CloseRequestResponse::KeepWindowShown
        });
        d.global::<Rt>().on_fmt_accel(|accel| {
            let (pre, win, post) = hotkeys::label(accel.as_str());
            HkLabel {
                pre: pre.into(),
                win,
                post: post.into(),
            }
        });
        let mut hidden_from_taskbar = false;
        d.window().on_winit_window_event(move |w, ev| {
            if !hidden_from_taskbar {
                hidden_from_taskbar = winapi::hide_from_taskbar(w);
            }
            match ev {
                winit::event::WindowEvent::Focused(false) => with_app(|a| {
                    a.commit_rename();
                    // The browser build ended a recording on blur, which a deactivation also is.
                    a.dash.set_hk_recording(0);
                }),
                winit::event::WindowEvent::ThemeChanged(_) => with_app(|a| {
                    let mode = a.s.borrow().theme_mode.clone();
                    if mode == "system" {
                        a.apply_theme(&mode);
                    }
                }),
                winit::event::WindowEvent::ModifiersChanged(m) => {
                    with_app(|a| a.mods.set(m.state()));
                }
                winit::event::WindowEvent::KeyboardInput { event, .. } => {
                    let recording = with_app_value(|a| {
                        let rec = a.dash.get_hk_recording() != 0;
                        if rec && event.state == winit::event::ElementState::Pressed {
                            a.record_key(event);
                        }
                        rec
                    });
                    if recording == Some(true) {
                        return EventResult::PreventDefault;
                    }
                }
                #[cfg(feature = "ui-test")]
                winit::event::WindowEvent::RedrawRequested => seams::count_redraw(),
                _ => {}
            }
            EventResult::Propagate
        });

        let m = &self.menu;
        m.on_escape(|| with_app(|a| a.close_menu()));
        m.on_chosen(|action| with_app(|a| a.menu_chosen(action.as_str())));
        m.window().on_close_requested(|| {
            with_app(|a| a.close_menu());
            CloseRequestResponse::KeepWindowShown
        });
        let mut hidden_from_taskbar = false;
        m.window().on_winit_window_event(move |w, ev| {
            if !hidden_from_taskbar {
                hidden_from_taskbar = winapi::hide_from_taskbar(w);
            }
            match ev {
                winit::event::WindowEvent::Focused(true) => {
                    with_app(|a| a.menu_focused.set(true));
                }
                winit::event::WindowEvent::Focused(false) => with_app(|a| {
                    a.menu_focused.set(false);
                    // The click that opens the menu can briefly deactivate it. Ignoring that blur
                    // must not leave a menu that never closes if focus does not come back.
                    let fresh = a
                        .menu_opened_at
                        .get()
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(150));
                    if fresh {
                        Timer::single_shot(Duration::from_millis(160), || {
                            with_app(|a| {
                                if !a.menu_focused.get() {
                                    a.close_menu();
                                }
                            });
                        });
                    } else {
                        a.close_menu();
                    }
                }),
                _ => {}
            }
            EventResult::Propagate
        });
    }

    // ---- theme ----

    fn apply_theme(&self, mode: &str) {
        let dark = resolve_dark(mode);
        {
            let mut st = self.s.borrow_mut();
            st.theme_mode = mode.to_string();
            st.dark = dark;
        }
        self.dash.global::<Theme>().set_dark(dark);
        self.menu.global::<Theme>().set_dark(dark);
        self.render();
    }

    // ---- drawing the list ----

    fn current_monitor(&self, mons: &[winapi::Monitor]) -> Option<winapi::Monitor> {
        let p = self.dash.window().position();
        monitor_at(mons, p.x, p.y)
            .or_else(|| mons.iter().find(|m| m.primary).copied())
            .or_else(|| mons.first().copied())
    }

    fn render(&self) {
        let now = model::now();
        let (rows, chips) = {
            let mut st = self.s.borrow_mut();
            if st.settings_open {
                return;
            }
            // A close is confirmed once its session is gone from the backend list.
            let live: HashSet<String> = st.sessions.iter().map(|s| s.id.clone()).collect();
            st.pending_close.retain(|id, _| live.contains(id));
            let visible: Vec<&model::Sess> = st
                .sessions
                .iter()
                .filter(|s| !st.pending_close.contains_key(&s.id))
                .collect();
            let rows: Vec<RowVM> = visible.iter().map(|s| row_vm(s, now, st.dark)).collect();
            let chips: Vec<ChipVM> = ["needs", "yourturn", "working", "done"]
                .iter()
                .map(|key| {
                    let n = visible.iter().filter(|s| s.state == *key).count();
                    ChipVM {
                        dot: theme::bar(st.dark, key),
                        n: n.to_string().into(),
                        zero: n == 0,
                    }
                })
                .collect();
            (rows, chips)
        };
        sync_model(&self.rows, rows, |r| r.id.to_string());
        sync_model(&self.chips, chips, |_| String::new());
    }

    /// How tall the list may grow on the monitor the panel is on. Only a show or a monitor change
    /// can alter it, so it is not part of every render.
    fn update_list_cap(&self, mons: &[winapi::Monitor]) {
        if let Some(m) = self.current_monitor(mons) {
            let cap = logic::list_cap(m.work_h as f64 / m.scale);
            self.dash.set_list_max(cap as f32);
        }
    }

    /// Re-reads the sessions after something the user did, rather than waiting for the heartbeat.
    fn refresh(&self) {
        let sessions = model::load();
        self.s.borrow_mut().sessions = sessions;
        self.render();
    }

    /// Between heartbeats, keeps the age text current. Only a row whose text changed is touched.
    fn tick_ages(&self) {
        let now = model::now();
        let updates: Vec<(usize, RowVM)> = {
            let st = self.s.borrow();
            if st.settings_open {
                return;
            }
            (0..self.rows.row_count())
                .filter_map(|i| {
                    let vm = self.rows.row_data(i)?;
                    let s = st.sessions.iter().find(|s| s.id == vm.id.as_str())?;
                    let meta = logic::meta_for(&s.terminal, s.updated, s.mute_until, now);
                    (vm.meta.as_str() != meta).then(|| {
                        let mut vm = vm;
                        vm.meta = meta.into();
                        (i, vm)
                    })
                })
                .collect()
        };
        for (i, vm) in updates {
            self.rows.set_row_data(i, vm);
        }
    }

    // ---- row gestures ----

    fn row_activated(&self, id: &str, alt: bool, shift: bool) {
        if self.s.borrow().renaming.is_some() {
            return;
        }
        if alt {
            self.start_rename(id);
        } else if shift {
            actions::ai_rename(id);
        } else {
            actions::jump(id);
        }
    }

    fn start_rename(&self, id: &str) {
        let name = {
            let mut st = self.s.borrow_mut();
            let Some(s) = st.sessions.iter().find(|s| s.id == id) else {
                return;
            };
            let name = s.topic.clone();
            st.renaming = Some(id.to_string());
            name
        };
        self.dash.set_rename_text(name.into());
        self.dash.set_renaming_id(id.into());
    }

    /// Any press outside the input counts as the input losing focus.
    fn commit_rename(&self) {
        let id = self.s.borrow().renaming.clone();
        if let Some(id) = id {
            self.finish_rename(&id, true);
        }
    }

    fn finish_rename(&self, id: &str, commit: bool) {
        {
            let mut st = self.s.borrow_mut();
            if st.renaming.as_deref() != Some(id) {
                return;
            }
            st.renaming = None;
        }
        let text = self.dash.get_rename_text();
        self.dash.set_renaming_id(SharedString::new());
        if commit {
            model::set_label(id, text.as_str());
            self.refresh();
        } else {
            self.render();
        }
    }

    /// Right-click: close the terminal tab, hide the row at once and confirm against the backend
    /// list. If the session is somehow still alive when the grace timer fires, the row comes back.
    fn close_optimistically(&self, id: &str) {
        actions::close(id);
        let timer = Timer::default();
        let owned = id.to_string();
        timer.start(TimerMode::SingleShot, CLOSE_GRACE, move || {
            with_app(|a| {
                a.s.borrow_mut().pending_close.remove(&owned);
                a.render();
            });
        });
        self.s
            .borrow_mut()
            .pending_close
            .insert(id.to_string(), timer);
        self.render();
        self.refresh();
    }

    // ---- options pane ----

    fn gear_clicked(&self) {
        let open = self.s.borrow().settings_open;
        if open {
            self.set_settings_open(false);
            return;
        }
        let o = config::load_options();
        let terminals: Vec<TerminalOpt> = terminals::spawn_targets()
            .into_iter()
            .map(|(id, label)| TerminalOpt {
                id: id.into(),
                label: label.into(),
            })
            .collect();
        // A <select> given a value it has no option for shows blank and reads back as "".
        let known = |id: &str| terminals.iter().any(|t| t.id == id);
        let terminal = if known(&o.new_session_terminal) {
            o.new_session_terminal
        } else {
            String::new()
        };
        let theme = if ["system", "dark", "light"].contains(&o.theme.as_str()) {
            o.theme
        } else {
            String::new()
        };
        self.dash.set_hk_recording(0);
        self.dash.set_settings(Settings {
            new_session_cmd: o.new_session_cmd.into(),
            new_session_terminal: terminal.into(),
            theme: theme.into(),
            hotkey_jump: o.hotkey_jump.into(),
            hotkey_new: o.hotkey_new.into(),
            auto_hide: o.auto_hide,
            auto_show: o.auto_show,
            autostart: o.autostart,
            terminals: ModelRc::new(VecModel::from(terminals)),
        });
        self.set_settings_open(true);
    }

    /// One key press while a hotkey field records: Escape cancels, a usable combo is stored.
    fn record_key(&self, ev: &winit::event::KeyEvent) {
        match hotkeys::capture(self.mods.get(), ev.physical_key, &ev.logical_key) {
            hotkeys::Capture::Wait => {}
            hotkeys::Capture::Cancel => self.dash.set_hk_recording(0),
            hotkeys::Capture::Bound(combo) => {
                let mut s = self.dash.get_settings();
                if self.dash.get_hk_recording() == 1 {
                    s.hotkey_jump = combo.into();
                } else {
                    s.hotkey_new = combo.into();
                }
                self.dash.set_settings(s);
                self.dash.set_hk_recording(0);
            }
        }
    }

    fn set_settings_open(&self, open: bool) {
        self.dash.set_hk_recording(0);
        self.s.borrow_mut().settings_open = open;
        self.dash.set_settings_open(open);
        if !open {
            self.render();
        }
    }

    fn settings_save(&self) {
        let s = self.dash.get_settings();
        let o = config::Options {
            new_session_cmd: s.new_session_cmd.to_string(),
            new_session_terminal: s.new_session_terminal.to_string(),
            theme: s.theme.to_string(),
            hotkey_jump: s.hotkey_jump.to_string(),
            hotkey_new: s.hotkey_new.to_string(),
            auto_hide: s.auto_hide,
            auto_show: s.auto_show,
            autostart: s.autostart,
        };
        config::save_options(&o);
        self.register_hotkeys();
        self.set_settings_open(false);
        if o.theme != self.s.borrow().theme_mode {
            self.apply_theme(&o.theme);
        }
    }

    // ---- showing, hiding, placing ----

    fn restore_position(&self) {
        let w = self.dash.window();
        let mons = winapi::monitors(w);
        // Off Windows the monitor list comes from the native window, which winit creates only once
        // the event loop runs. Slint keeps a position set before that and applies it on creation;
        // show_dashboard places the panel again once the window exists.
        if mons.is_empty() {
            if let Some((x, y)) = config::saved_position() {
                w.set_position(PhysicalPosition::new(x, y));
            }
            return;
        }
        let saved =
            config::saved_position().filter(|&(x, y)| logic::point_on_any(&rects(&mons), x, y));
        let (x, y) = match saved {
            Some(p) => p,
            None => match self.current_monitor(&mons) {
                Some(m) => logic::top_right(m.rect, m.scale, (WINDOW_W * m.scale).round() as i32),
                None => return,
            },
        };
        w.set_position(PhysicalPosition::new(x, y));
    }

    /// Shows the panel where the user left it. With `focus` false this is a background show and
    /// must not take focus from whatever the user is typing into.
    fn show_dashboard(&self, focus: bool) {
        let mode = self.s.borrow().theme_mode.clone();
        if mode == "system" {
            let dark = resolve_dark(&mode);
            if dark != self.s.borrow().dark {
                self.apply_theme(&mode);
            }
        }
        {
            let mut st = self.s.borrow_mut();
            st.sessions = model::load();
            st.dirty = false;
        }
        self.render();
        let mons = winapi::monitors(self.dash.window());
        self.update_list_cap(&mons);
        self.restore_position();
        winapi::show_passive(&self.dash);
        if focus {
            winapi::activate(self.dash.window());
        }
        self.restore_position();
        // The native window exists only once the event loop has run it.
        Timer::single_shot(Duration::from_millis(50), || {
            with_app(|a| {
                winapi::hide_from_taskbar(a.dash.window());
                winapi::rearm_transparency(a.dash.window());
                #[cfg(not(windows))]
                a.restore_position();
            });
        });
        self.tick
            .start(TimerMode::Repeated, Duration::from_secs(1), || {
                with_app(|a| a.tick_ages());
            });
    }

    fn hide_dashboard(&self) {
        self.tick.stop();
        let _ = self.dash.hide();
    }

    fn toggle_dashboard(&self) {
        if self.dash.window().is_visible() {
            self.hide_dashboard();
        } else {
            self.show_dashboard(true);
        }
    }

    /// One heartbeat's window bookkeeping: remember where the user has dragged the panel, and
    /// recover its spot when a display sleeps or disconnects under it.
    fn window_upkeep(&self) {
        let w = self.dash.window();
        let mons = winapi::monitors(w);
        let rs = rects(&mons);
        let fp = logic::monitor_fingerprint(&rs);
        let visible = w.is_visible();

        let (changed, first, rearm) = {
            let mut st = self.s.borrow_mut();
            let changed = st.last_monitors.as_ref().is_some_and(|prev| prev != &fp);
            let first = st.last_monitors.is_none();
            st.last_monitors = Some(fp);
            let rearm = cfg!(windows) && (changed || transparency_due(&mut st.rearm_clock));
            if changed {
                st.save_suppressed_until = Some(Instant::now() + SAVE_SUPPRESS);
            }
            (changed, first, rearm)
        };

        if rearm {
            winapi::rearm_transparency(w);
            winapi::rearm_transparency(self.menu.window());
        }
        if changed {
            self.update_list_cap(&mons);
            if visible {
                self.restore_position();
            }
            return;
        }
        if first || !visible {
            return;
        }
        let suppressed = self
            .s
            .borrow()
            .save_suppressed_until
            .is_some_and(|t| Instant::now() < t);
        if suppressed {
            return;
        }
        let p = w.position();
        let spot = Some((p.x, p.y));
        if logic::point_on_any(&rs, p.x, p.y) && self.s.borrow().saved_pos != spot {
            config::save_position(p.x, p.y);
            self.s.borrow_mut().saved_pos = spot;
        }
    }

    // ---- heartbeat ----

    fn on_beat(&self, sessions: Vec<model::Sess>, hide: bool, show: bool) {
        let now = model::now();
        self.update_tray(&sessions, now);

        let pulse = Pulse::of(&sessions);
        let action = {
            let mut st = self.s.borrow_mut();
            let action = logic::auto_action(&st.prev_pulse, &pulse, hide, show);
            st.prev_pulse = pulse;
            if st.sessions != sessions {
                st.sessions = sessions;
                st.dirty = true;
            }
            action
        };
        match action {
            // A passive panel reacting to a background event: stealing focus mid-keystroke would be
            // worse than not showing at all.
            logic::Auto::Show => self.show_dashboard(false),
            logic::Auto::Hide => self.hide_dashboard(),
            logic::Auto::Nothing => {}
        }
        // Nothing is drawn while the panel is hidden; the next show draws what changed.
        let drawn = self.dash.window().is_visible() && self.s.borrow().dirty;
        if drawn {
            self.s.borrow_mut().dirty = false;
            self.render();
        }
        self.window_upkeep();
    }

    // ---- tray ----

    fn install_tray(&self) {
        let Ok(icon) = Icon::from_rgba(
            logic::badge_rgba("idle", 0),
            logic::BADGE_SIZE,
            logic::BADGE_SIZE,
        ) else {
            return;
        };
        let built = TrayIconBuilder::new()
            .with_id("main")
            .with_tooltip("Claude sessions")
            .with_icon(icon)
            .build();
        match built {
            Ok(icon) => *self.tray.borrow_mut() = Some(TrayState { icon, cache: None }),
            Err(e) => eprintln!("claude-sessions: could not create the tray icon: {e}"),
        }
        TrayIconEvent::set_event_handler(Some(|ev: TrayIconEvent| {
            let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = ev
            else {
                return;
            };
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|a| match button {
                    MouseButton::Left => a.jump_to_top(),
                    MouseButton::Right => a.open_menu(position.x, position.y),
                    _ => {}
                });
            });
        }));
    }

    /// The icon and tooltip derive from three counts; nothing is rebuilt unless they moved.
    fn update_tray(&self, sessions: &[model::Sess], now: f64) {
        let mut tray = self.tray.borrow_mut();
        let Some(t) = tray.as_mut() else {
            return;
        };
        let triple = logic::tray_triple(sessions, now);
        if t.cache == Some(triple) {
            return;
        }
        t.cache = Some(triple);
        let (top, n) = logic::tray_top(triple);
        if let Ok(icon) = Icon::from_rgba(
            logic::badge_rgba(top, n),
            logic::BADGE_SIZE,
            logic::BADGE_SIZE,
        ) {
            let _ = t.icon.set_icon(Some(icon));
        }
        let _ = t.icon.set_tooltip(Some(logic::tooltip(triple)));
    }

    /// Left click and the jump hotkey: the top unmuted session, else the dashboard toggles.
    fn jump_to_top(&self) {
        if !actions::jump_to_top() {
            self.toggle_dashboard();
        }
    }

    // ---- tray menu ----

    fn open_menu(&self, x: f64, y: f64) {
        let sessions = model::load();
        let markers = install::marker_status();
        let dark = resolve_dark(&config::theme());
        self.menu.global::<Theme>().set_dark(dark);

        let none = slint::Color::from_argb_u8(0, 0, 0, 0);
        let item = |label: &str, action: String, dot: Option<slint::Color>, disabled: bool| {
            (
                MenuKind::Item,
                MenuRowVM {
                    separator: false,
                    label: label.into(),
                    dot: dot.unwrap_or(none),
                    has_dot: dot.is_some(),
                    disabled,
                    action: action.into(),
                    y: 0.0,
                },
            )
        };
        let sep = || {
            (
                MenuKind::Separator,
                MenuRowVM {
                    separator: true,
                    label: SharedString::new(),
                    dot: none,
                    has_dot: false,
                    disabled: true,
                    action: SharedString::new(),
                    y: 0.0,
                },
            )
        };
        let mut entries: Vec<(MenuKind, MenuRowVM)> = Vec::new();
        if sessions.is_empty() {
            entries.push(item("No active sessions", String::new(), None, true));
        }
        for s in &sessions {
            entries.push(item(
                &s.topic,
                format!("session:{}", s.id),
                Some(theme::bar(dark, &s.state)),
                false,
            ));
        }
        entries.push(sep());
        entries.push(item("Show / hide dashboard", "toggle".into(), None, false));
        entries.push(item("New Claude session", "new".into(), None, false));
        match markers {
            install::MarkerStatus::Missing => entries.push(item(
                "Add turn markers to CLAUDE.md",
                "markers".into(),
                None,
                false,
            )),
            install::MarkerStatus::Outdated => entries.push(item(
                "Update turn markers in CLAUDE.md",
                "markers".into(),
                None,
                false,
            )),
            _ => {}
        }
        entries.push(sep());
        entries.push(item("Quit", "quit".into(), None, false));

        let kinds: Vec<MenuKind> = entries.iter().map(|(k, _)| *k).collect();
        let (ys, panel_h) = logic::menu_layout(&kinds);
        let rows: Vec<MenuRowVM> = entries
            .into_iter()
            .zip(ys)
            .map(|((_, mut r), y)| {
                r.y = y;
                r
            })
            .collect();
        self.menu_rows.set_vec(rows);
        self.menu.set_panel_h(panel_h);

        let mons = winapi::monitors(self.dash.window());
        let mon = monitor_at(&mons, x as i32, y as i32);
        let scale = mon.map_or(1.0, |m| m.scale);
        let w = ((logic::MENU_PANEL_W + 2.0 * logic::MENU_GUTTER) * scale).ceil() as i32;
        let h = ((panel_h as f64 + 2.0 * logic::MENU_GUTTER) * scale).ceil() as i32;
        let (px, py) = logic::menu_position((x, y), mon.map(|m| m.rect), w, h, scale);
        self.menu
            .window()
            .set_position(PhysicalPosition::new(px, py));
        self.menu_focused.set(false);
        let opened = Instant::now();
        self.menu_opened_at.set(Some(opened));
        winapi::show_passive(&self.menu);
        winapi::activate(self.menu.window());
        // Windows can refuse the activation (foreground lock); with no focus there is never a blur
        // either, so nothing else would close the menu. The timestamp ties the timer to this open.
        Timer::single_shot(Duration::from_millis(400), move || {
            with_app(|a| {
                if a.menu_opened_at.get() == Some(opened) && !a.menu_focused.get() {
                    a.close_menu();
                }
            });
        });
        // The native window may not exist yet on the very first open.
        Timer::single_shot(Duration::from_millis(30), || {
            with_app(|a| {
                winapi::hide_from_taskbar(a.menu.window());
            });
        });
        self.menu.invoke_take_focus();
    }

    fn close_menu(&self) {
        if self.menu_opened_at.take().is_some() {
            let _ = self.menu.hide();
        }
    }

    fn menu_chosen(&self, action: &str) {
        self.close_menu();
        match action {
            "toggle" => self.toggle_dashboard(),
            "new" => actions::new_session(),
            "markers" => {
                std::thread::spawn(|| {
                    let _ = install::sync_claude_md_markers();
                });
            }
            "quit" => {
                let _ = slint::quit_event_loop();
            }
            a => {
                if let Some(id) = a.strip_prefix("session:") {
                    actions::jump(id);
                }
            }
        }
    }

    // ---- global hotkeys ----

    fn install_hotkeys(&self) {
        match GlobalHotKeyManager::new() {
            Ok(mgr) => {
                *self.hotkeys.borrow_mut() = Some(Hotkeys {
                    mgr,
                    bound: Vec::new(),
                });
            }
            Err(e) => eprintln!("claude-sessions: global hotkeys unavailable: {e}"),
        }
        GlobalHotKeyEvent::set_event_handler(Some(|ev: GlobalHotKeyEvent| {
            if ev.state() != HotKeyState::Pressed {
                return;
            }
            let _ = slint::invoke_from_event_loop(move || with_app(|a| a.on_hotkey(ev.id())));
        }));
    }

    /// (Re)registers both hotkeys from config. Everything is unregistered first so a rebind leaves
    /// no old combo live. A combo that does not parse or is taken by another app is logged and
    /// skipped; the widget still runs.
    fn register_hotkeys(&self) {
        let mut guard = self.hotkeys.borrow_mut();
        let Some(hs) = guard.as_mut() else {
            return;
        };
        let old: Vec<HotKey> = hs.bound.drain(..).map(|(hk, _)| hk).collect();
        let _ = hs.mgr.unregister_all(&old);
        for (accel, what, which) in [
            (config::hotkey_jump(), "jump", Hk::Jump),
            (config::hotkey_new(), "new-session", Hk::New),
        ] {
            if accel.is_empty() {
                continue;
            }
            let hk = match hotkeys::parse(&accel) {
                Ok(hk) => hk,
                Err(e) => {
                    eprintln!("claude-sessions: could not bind {what} hotkey {accel:?}: {e}");
                    continue;
                }
            };
            match hs.mgr.register(hk) {
                Ok(()) => hs.bound.push((hk, which)),
                Err(e) => eprintln!("claude-sessions: could not bind {what} hotkey {accel:?}: {e}"),
            }
        }
    }

    fn on_hotkey(&self, id: u32) {
        let which = self.hotkeys.borrow().as_ref().and_then(|hs| {
            hs.bound
                .iter()
                .find(|(hk, _)| hk.id() == id)
                .map(|(_, w)| *w)
        });
        match which {
            Some(Hk::Jump) => self.jump_to_top(),
            Some(Hk::New) => actions::new_session(),
            None => {}
        }
    }
}

fn row_vm(s: &model::Sess, now: f64, dark: bool) -> RowVM {
    let muted = s.muted(now);
    let (glow, glow0) = if muted {
        let none = slint::Color::from_argb_u8(0, 0, 0, 0);
        (none, none)
    } else {
        theme::glow(dark, &s.state)
    };
    RowVM {
        id: s.id.clone().into(),
        name: s.topic.clone().into(),
        meta: logic::meta_for(&s.terminal, s.updated, s.mute_until, now).into(),
        bar: theme::bar(dark, &s.state),
        glow,
        glow0,
        muted,
        tint_name: !muted && theme::is_active(&s.state) && theme::tints_names(dark),
    }
}

/// Whether to re-apply transparency this heartbeat: after a wall-clock gap (the machine slept —
/// SystemTime, since Instant may not advance across sleep) or every ~30s as a catch-all for a DWM
/// restart nothing else reveals (a display waking without a layout change).
fn transparency_due(clock: &mut (Option<std::time::SystemTime>, u32)) -> bool {
    let now = std::time::SystemTime::now();
    let slept = clock.0.is_some_and(|prev| {
        now.duration_since(prev)
            .is_ok_and(|gap| gap > Duration::from_secs(10))
    });
    clock.0 = Some(now);
    clock.1 += 1;
    if slept || clock.1 >= 20 {
        clock.1 = 0;
        return true;
    }
    false
}
