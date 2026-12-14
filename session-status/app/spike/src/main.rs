use slint::winit_030::{winit, WinitWindowAccessor};
use slint::{ComponentHandle, ModelRc, PhysicalPosition, Timer, TimerMode, VecModel};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

mod stl_shims;
mod win;

slint::include_modules!();

static REDRAWS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static CTX: RefCell<Option<Rc<Ctx>>> = const { RefCell::new(None) };
}

fn get_ctx() -> Rc<Ctx> {
    CTX.with(|c| c.borrow().clone().expect("ctx"))
}

#[derive(Clone, Default)]
struct Args {
    renderer: String,
    scenario: String,
    rows: usize,
    out: String,
    quads: bool,
    px: i32,
    py: i32,
    blur: (f32, f32, f32),
}

fn parse() -> Args {
    let mut a = Args { renderer: "skia".into(), scenario: "idle".into(), rows: 6, out: ".".into(), quads: true, px: 1500, py: 120, blur: (14.0, 3.0, 0.0), ..Default::default() };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let v = |it: &mut std::iter::Skip<std::env::Args>| it.next().unwrap_or_default();
        match k.as_str() {
            "--renderer" => a.renderer = v(&mut it),
            "--scenario" => a.scenario = v(&mut it),
            "--rows" => a.rows = v(&mut it).parse().unwrap_or(6),
            "--out" => a.out = v(&mut it),
            "--solid" => a.quads = false,
            "--blur" => {
                let v: Vec<f32> = v(&mut it).split(',').filter_map(|x| x.parse().ok()).collect();
                a.blur = (v[0], v[1], v[2]);
            }
            "--pos" => {
                let s = v(&mut it);
                let (x, y) = s.split_once(',').unwrap_or(("1500", "120"));
                a.px = x.parse().unwrap_or(1500);
                a.py = y.parse().unwrap_or(120);
            }
            _ => {}
        }
    }
    a
}

fn log(s: impl AsRef<str>) {
    println!("[{:>8.3}] {}", START.with(|t| t.elapsed().as_secs_f64()), s.as_ref());
}

thread_local! {
    static START: std::time::Instant = std::time::Instant::now();
}

fn rows_model(n: usize) -> ModelRc<RowVM> {
    use slint::Color;
    let data = [
        ("Fix the login redirect", "41s", (255, 69, 58), false, false),
        ("Refactor widget list", "5m", (255, 214, 10), false, false),
        ("Slint GUI spike", "IDE · 12m", (52, 199, 89), false, false),
        ("Review PR 214", "1h", (142, 142, 147), false, true),
        ("Spike text compare", "3m", (52, 199, 89), false, false),
        ("Old notes", "muted · 40m", (90, 90, 94), true, true),
        ("Translate strings", "9m", (255, 69, 58), false, false),
        ("Release notes", "3h", (142, 142, 147), false, true),
    ];
    let v: Vec<RowVM> = (0..n)
        .map(|i| {
            let (name, meta, (r, g, b), muted, idle) = data[i % data.len()];
            RowVM {
                name: name.into(),
                meta: meta.into(),
                bar: Color::from_rgb_u8(r, g, b),
                glow: Color::from_argb_u8(if idle { 17 } else { 56 }, r, g, b),
                glow0: Color::from_argb_u8(0, r, g, b),
                muted,
            }
        })
        .collect();
    ModelRc::new(VecModel::from(v))
}

fn chips_model() -> ModelRc<ChipVM> {
    use slint::Color;
    let c = |r, g, b, n: &str, zero| ChipVM { dot: Color::from_rgb_u8(r, g, b), n: n.into(), zero };
    ModelRc::new(VecModel::from(vec![c(255, 69, 58, "2", false), c(255, 214, 10, "1", false), c(52, 199, 89, "2", false), c(142, 142, 147, "0", true)]))
}

struct Ctx {
    panel: Panel,
    menu: Menu,
    backdrop: Backdrop,
    args: Args,
    menu_opened_at: Cell<Option<std::time::Instant>>,
}

fn after(ms: u64, f: impl FnOnce() + 'static) {
    Timer::single_shot(Duration::from_millis(ms), f);
}

fn open_menu(ctx: &Rc<Ctx>, x: i32, y: i32, focus: bool) {
    let m = &ctx.menu;
    let w = m.window();
    let (mw, mh) = (224, 174);
    // Opens up-left of the point like the tray menu does: right edge (minus the gutter) at the cursor.
    w.set_position(PhysicalPosition::new(x - mw + 12, y - mh + 8));
    ctx.menu_opened_at.set(Some(std::time::Instant::now()));
    m.show().unwrap();
    if focus {
        w.with_winit_window(|ww| ww.focus_window());
        m.invoke_take_focus();
    }
    log(format!("menu opened at {x},{y} focus={focus}"));
}

fn close_menu(ctx: &Rc<Ctx>, why: &str) {
    if ctx.menu_opened_at.take().is_some() {
        let _ = ctx.menu.hide();
        log(format!("menu closed: {why}"));
    }
}

fn main() {
    START.with(|_| {});
    let args = parse();
    log(format!("args renderer={} scenario={}", args.renderer, args.scenario));

    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(args.renderer.clone())
        .with_winit_window_attributes_hook(|attrs| {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs.with_skip_taskbar(true).with_active(false)
        })
        .select()
        .expect("backend");

    let panel = Panel::new().unwrap();
    let menu = Menu::new().unwrap();
    let backdrop = Backdrop::new().unwrap();
    panel.set_rows(rows_model(args.rows));
    panel.set_chips(chips_model());
    panel.set_blur_a(args.blur.0);
    panel.set_blur_b(args.blur.1);
    panel.set_inset(args.blur.2);
    backdrop.set_quads(args.quads);

    let ctx = Rc::new(Ctx { panel, menu, backdrop, args: args.clone(), menu_opened_at: Cell::new(None) });
    CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    // Interaction logging for part f.
    {
        let ctx2 = ctx.clone();
        ctx.panel.on_row_pointer(move |i, b, alt| {
            log(format!("row {i} pointer {b:?} alt={alt}"));
            let _ = &ctx2;
        });
        ctx.panel.on_row_moved(|i, x| log(format!("row {i} moved x={x}")));
        ctx.panel.on_close_clicked(|| log("close clicked"));
        ctx.panel.on_plus_clicked(|| log("plus clicked"));
        let c = ctx.clone();
        ctx.panel.on_header_down(move || {
            log("header down -> drag_window");
            if !NO_DRAG.load(Ordering::Relaxed) {
                c.panel.window().with_winit_window(|w| {
                    let _ = w.drag_window();
                });
            }
        });
        let c = ctx.clone();
        ctx.menu.on_escape(move || close_menu(&c, "escape"));
        let c = ctx.clone();
        ctx.menu.on_chosen(move |s| {
            log(format!("menu chosen {s}"));
            close_menu(&c, "chosen");
        });
    }

    // Redraw counting + focus-loss handling for the menu.
    {
        let c = ctx.clone();
        ctx.menu.window().on_winit_window_event(move |_w, ev| {
            if let winit::event::WindowEvent::Focused(false) = ev {
                // The tray click that opens the menu briefly deactivates it on some paths; ignore the first 150 ms.
                let fresh = c.menu_opened_at.get().is_some_and(|t| t.elapsed() < Duration::from_millis(150));
                if !fresh {
                    close_menu(&c, "focus lost");
                }
            }
            if matches!(ev, winit::event::WindowEvent::RedrawRequested) {
                REDRAWS.fetch_add(1, Ordering::Relaxed);
            }
            slint::winit_030::EventResult::Propagate
        });
        ctx.panel.window().on_winit_window_event(|_w, ev| {
            if matches!(ev, winit::event::WindowEvent::RedrawRequested) {
                REDRAWS.fetch_add(1, Ordering::Relaxed);
            }
            slint::winit_030::EventResult::Propagate
        });
    }

    // Tray + hotkey, both living on the Slint/winit event loop thread.
    let tray = build_tray();
    let (hk_mgr, hk_id) = build_hotkey();
    {
        let menu_at = !matches!(args.scenario.as_str(), "idle" | "measure" | "measure-hidden");
        tray_icon::TrayIconEvent::set_event_handler(Some(move |ev: tray_icon::TrayIconEvent| {
            let _ = slint::invoke_from_event_loop(move || {
                let c = get_ctx();
                if let tray_icon::TrayIconEvent::Click { button, button_state: tray_icon::MouseButtonState::Up, position, .. } = ev {
                    log(format!("tray click {button:?} at {},{}", position.x, position.y));
                    match button {
                        tray_icon::MouseButton::Left => log("tray left -> jump to top session"),
                        tray_icon::MouseButton::Right => {
                            let (x, y) = if menu_at { (c.args.px + 600, c.args.py + 400) } else { (position.x as i32, position.y as i32) };
                            open_menu(&c, x, y, c.args.scenario != "menu-nofocus");
                        }
                        _ => {}
                    }
                }
            });
        }));
        global_hotkey::GlobalHotKeyEvent::set_event_handler(Some(move |ev: global_hotkey::GlobalHotKeyEvent| {
            if ev.id == hk_id && ev.state == global_hotkey::HotKeyState::Pressed {
                let _ = slint::invoke_from_event_loop(|| log("hotkey pressed"));
            }
        }));
    }

    // Place and show.
    ctx.backdrop.window().set_position(PhysicalPosition::new(args.px - 40, args.py - 20));
    ctx.panel.window().set_position(PhysicalPosition::new(args.px, args.py));
    let testing = !matches!(args.scenario.as_str(), "idle" | "measure" | "measure-hidden" | "activation" | "taskbar");
    if testing {
        ctx.backdrop.show().unwrap();
    }
    ctx.panel.show().unwrap();
    log(format!("fg after show: {}", win::foreground_desc(&ctx.panel.window())));
    after(300, {
        let c = ctx.clone();
        move || {
            log(format!("exstyle: {}", win::exstyle_desc(&c.panel.window())));
            for l in win::list_own_windows() {
                log(format!("  own window {l}"));
            }
        }
    });
    if testing {
        // The native handle only exists once the event loop has run, so the no-activate styles go on afterwards.
        let c = ctx.clone();
        after(100, move || {
            win::make_noactivate_tool(&c.backdrop.window());
            win::make_noactivate(&c.panel.window());
            log(format!("panel hwnd={:?} size={:?} pos={:?}", win::hwnd(&c.panel.window()), c.panel.window().size(), c.panel.window().position()));
        });
    }

    // Report stats periodically.
    let rep = Timer::default();
    rep.start(TimerMode::Repeated, Duration::from_secs(5), || log(format!("redraws so far: {}", REDRAWS.load(Ordering::Relaxed))));

    let c = ctx.clone();
    let scenario = args.scenario.clone();
    after(if testing { 1500 } else { 800 }, move || run_scenario(c, &scenario));

    slint::run_event_loop_until_quit().unwrap();
    drop((tray, hk_mgr, rep));
}

fn build_tray() -> tray_icon::TrayIcon {
    let mut rgba = vec![0u8; 32 * 32 * 4];
    for (i, px) in rgba.chunks_mut(4).enumerate() {
        let (x, y) = ((i % 32) as f32 - 15.5, (i / 32) as f32 - 15.5);
        if x * x + y * y < 14.0 * 14.0 {
            px.copy_from_slice(&[52, 199, 89, 255]);
        }
    }
    tray_icon::TrayIconBuilder::new()
        .with_tooltip("Claude sessions spike")
        .with_icon(tray_icon::Icon::from_rgba(rgba, 32, 32).unwrap())
        .build()
        .expect("tray")
}

fn build_hotkey() -> (global_hotkey::GlobalHotKeyManager, u32) {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    let m = global_hotkey::GlobalHotKeyManager::new().expect("hotkey mgr");
    let hk = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::F11);
    match m.register(hk) {
        Ok(()) => log("hotkey Ctrl+Alt+Shift+F11 registered"),
        Err(e) => log(format!("hotkey register failed: {e}")),
    }
    HK_ID.store(hk.id(), Ordering::Relaxed);
    (m, hk.id())
}

fn run_scenario(c: Rc<Ctx>, name: &str) {
    match name {
        "idle" | "measure" => {
            log("idle: nothing scheduled");
        }
        "measure-hidden" => {
            c.panel.hide().unwrap();
            log("hidden");
        }
        "hover-stress" => hover_stress(c),
        "taskbar" => {
            win::skip_taskbar(&c.panel.window());
            log("t0: skip_taskbar applied after first show");
            after(4000, move || {
                c.panel.hide().unwrap();
                log("hidden");
                after(500, move || {
                    win::show_passive(&c.panel);
                    win::skip_taskbar(&c.panel.window());
                    log("shown again + skip_taskbar");
                    after(4000, move || {
                        let _ = slint::quit_event_loop();
                    });
                });
            });
        }
        "hover-shot" => {
            c.panel.set_debug_hover(true);
            let hwnd = win::hwnd(&c.panel.window()).unwrap();
            win::post_mouse(hwnd, win::M::Move, 140, 45);
            win::post_mouse(hwnd, win::M::Move, 150, 45);
            after(600, move || {
                shot(&c, "hover");
                let _ = slint::quit_event_loop();
            });
        }
        "shots" => shots(c),
        "activation" => activation(c),
        "drag" => wait_idle(move || drag(c)),
        "flicker" => flicker(c),
        "input" => input(c),
        "menu" | "menu-nofocus" => menu_test(c),
        "paint-idle" => paint_idle(c),
        other => {
            log(format!("unknown scenario {other}"));
            let _ = slint::quit_event_loop();
        }
    }
}

fn shot(c: &Ctx, name: &str) {
    let w = c.panel.window();
    let (p, s) = (w.position(), w.size());
    let (x, y) = (p.x - 60, p.y - 30);
    let path = format!("{}/{}.bmp", c.args.out, name);
    win::capture_bmp(x, y, s.width as i32 + 120, s.height as i32 + 70, &path);
    log(format!("shot {name} {x},{y} {}x{}", s.width + 120, s.height + 70));
}

fn shots(c: Rc<Ctx>) {
    shot(&c, "panel-6rows");
    c.panel.set_rows(rows_model(2));
    let c2 = c.clone();
    after(600, move || {
        shot(&c2, "panel-2rows");
        c2.panel.set_rows(rows_model(8));
        let c3 = c2.clone();
        after(600, move || {
            shot(&c3, "panel-8rows");
            let _ = slint::quit_event_loop();
        });
    });
}

fn flicker(c: Rc<Ctx>) {
    let (p, _) = (c.panel.window().position(), 0);
    let region = (p.x, p.y, 328, 330);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop2 = stop.clone();
    let h = std::thread::spawn(move || win::capture_loop(region, stop2));
    let heights = [1usize, 8, 3, 7, 2, 6, 1, 8, 4, 5];
    let mut delay = 0;
    for (k, n) in heights.iter().cycle().take(40).enumerate() {
        let n = *n;
        let c2 = c.clone();
        delay += 70;
        after(delay, move || {
            c2.panel.set_rows(rows_model(n));
            if k == 0 {
                log("flicker run start");
            }
        });
    }
    after(delay + 500, move || {
        stop.store(true, Ordering::Relaxed);
        let (frames, bad_side, bad_panel, worst) = h.join().unwrap();
        log(format!("flicker: frames={frames} bad_side_frames={bad_side} bad_panel_frames={bad_panel} {worst}"));
        let _ = slint::quit_event_loop();
    });
}

static NO_DRAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn input(c: Rc<Ctx>) {
    NO_DRAG.store(true, Ordering::Relaxed);
    let hwnd = win::hwnd(&c.panel.window()).unwrap();
    // Window coordinates: rows start at y=33 (1px border + 28px header + 4px padding), 24px each.
    let y = 45;
    let steps: Vec<(u64, Box<dyn Fn()>)> = vec![
        (0, Box::new(move || win::post_mouse(hwnd, win::M::Move, 100, y))),
        (100, Box::new(move || win::post_mouse(hwnd, win::M::Move, 140, y))),
        (100, Box::new(move || win::post_mouse(hwnd, win::M::Move, 200, y))),
        (100, Box::new(move || { win::post_mouse(hwnd, win::M::MDown, 200, y); win::post_mouse(hwnd, win::M::MUp, 200, y) })),
        (100, Box::new(move || { win::post_mouse(hwnd, win::M::RDown, 200, y); win::post_mouse(hwnd, win::M::RUp, 200, y) })),
        (100, Box::new(move || { win::post_mouse(hwnd, win::M::LDown, 200, y); win::post_mouse(hwnd, win::M::LUp, 200, y) })),
        (100, Box::new({ let c = c.clone(); move || {
            c.panel.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: slint::platform::Key::Alt.into() });
            win::post_mouse(hwnd, win::M::Move, 200, y + 24); win::post_mouse(hwnd, win::M::LDown, 200, y + 24); win::post_mouse(hwnd, win::M::LUp, 200, y + 24);
        } })),
        (100, Box::new({ let c = c.clone(); move || {
            c.panel.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text: slint::platform::Key::Alt.into() });
        } })),
        (100, Box::new(move || { win::post_mouse(hwnd, win::M::Move, 164, 14); win::post_mouse(hwnd, win::M::LDown, 164, 14); win::post_mouse(hwnd, win::M::LUp, 164, 14); })),
        (100, Box::new(move || { win::post_mouse(hwnd, win::M::Move, 32, 15); win::post_mouse(hwnd, win::M::LDown, 32, 15); win::post_mouse(hwnd, win::M::LUp, 32, 15); })),
        (100, Box::new(move || { win::post_mouse(hwnd, win::M::Move, 100, 300); })),
    ];
    chain(steps, || {
        let _ = slint::quit_event_loop();
    });
}

fn drag(c: Rc<Ctx>) {
    let w = c.panel.window();
    win::raise_topmost(&w);
    let p0 = w.position();
    log(format!("window at {},{} before drag", p0.x, p0.y));
    let (sx, sy) = (p0.x + 164, p0.y + 14);
    std::thread::spawn(move || win::real_drag(sx, sy, 90, 70));
    let c2 = c.clone();
    after(1800, move || {
        let p1 = c2.panel.window().position();
        log(format!("window at {},{} after drag (delta {},{})", p1.x, p1.y, p1.x - p0.x, p1.y - p0.y));
        let _ = slint::quit_event_loop();
    });
}

fn chain(mut steps: Vec<(u64, Box<dyn Fn()>)>, done: impl FnOnce() + 'static) {
    if steps.is_empty() {
        after(300, done);
        return;
    }
    let (d, f) = steps.remove(0);
    after(d + 60, move || {
        f();
        chain(steps, done);
    });
}

static HK_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn wait_idle(then: impl FnOnce() + 'static) {
    let idle = win::idle_secs();
    if idle >= 20.0 && !win::foreground_is_wow() {
        log(format!("user idle {idle:.0}s, running activating tests"));
        then();
    } else {
        after(2000, move || wait_idle(then));
    }
}

fn menu_test(c: Rc<Ctx>) {
    let real = c.args.scenario == "menu";
    if real {
        wait_idle(move || menu_steps(c, true));
    } else {
        menu_steps(c, false);
    }
}

fn menu_steps(c: Rc<Ctx>, real: bool) {
    // Simulate the tray right click through the real tray window proc.
    let trigger = {
        let c = c.clone();
        move || {
            if real {
                open_menu(&c, c.args.px + 600, c.args.py + 400, true);
            } else {
                win::post_tray(win::T::Right);
            }
        }
    };
    trigger();
    let c2 = c.clone();
    after(700, move || {
        log(format!("menu visible={} fg_is_menu={}", c2.menu.window().is_visible(), win::foreground_is_window(&c2.menu.window())));
        win::capture_bmp(c2.args.px + 600 - 224 + 12 - 20, c2.args.py + 400 - 174 + 8 - 20, 270, 220, &format!("{}/menu-popup.bmp", c2.args.out));
        let menu_hwnd = win::hwnd(&c2.menu.window()).unwrap();
        win::post_key(menu_hwnd, 0x1B);
        let c3 = c2.clone();
        after(500, move || {
            log(format!("after escape: visible={}", c3.menu.window().is_visible()));
            trigger();
            let c4 = c3.clone();
            after(600, move || {
                log(format!("reopened visible={}", c4.menu.window().is_visible()));
                if real {
                    // Activating another window is what a click elsewhere does.
                    win::activate(&c4.backdrop.window());
                }
                let c5 = c4.clone();
                after(600, move || {
                    log(format!("after focus loss: visible={}", c5.menu.window().is_visible()));
                    close_menu(&c5, "test cleanup");
                    win::post_tray(win::T::Left);
                    after(300, move || {
                        win::post_hotkey(HK_ID.load(Ordering::Relaxed));
                        after(300, move || {
                            if real {
                                let c6 = c5.clone();
                                drag(c6);
                            } else {
                                let _ = slint::quit_event_loop();
                            }
                        });
                    });
                });
            });
        });
    });
}

fn paint_idle(c: Rc<Ctx>) {
    let n0 = REDRAWS.load(Ordering::Relaxed);
    log(format!("paint-idle start redraws={n0}"));
    after(10_000, move || {
        let n1 = REDRAWS.load(Ordering::Relaxed);
        log(format!("paint-idle 10 s idle redraws delta={}", n1 - n0));
        // Hover over a row: bloom follows the pointer, so redraws must happen only while it moves.
        let hwnd = win::hwnd(&c.panel.window()).unwrap();
        win::post_mouse(hwnd, win::M::Move, 100, 58);
        win::post_mouse(hwnd, win::M::Move, 120, 58);
        after(500, move || {
            let n2 = REDRAWS.load(Ordering::Relaxed);
            log(format!("after 2 moves redraws delta={}", n2 - n1));
            after(5_000, move || {
                let n3 = REDRAWS.load(Ordering::Relaxed);
                log(format!("5 s still-hover redraws delta={}", n3 - n2));
                let _ = slint::quit_event_loop();
            });
        });
    });
}

fn activation(c: Rc<Ctx>) {
    if win::foreground_is_wow() {
        log("foreground is wow, skipping");
        let _ = slint::quit_event_loop();
        return;
    }
    log(format!("fg before hide (first show was with_active(false)): {}", win::foreground_desc(&c.panel.window())));
    c.panel.hide().unwrap();
    let c2 = c.clone();
    after(400, move || {
        win::show_passive(&c2.panel);
        log("shown again via show_passive()");
        let c3 = c2.clone();
        after(400, move || {
            log(format!("fg after re-show: {}", win::foreground_desc(&c3.panel.window())));
            let _ = slint::quit_event_loop();
        });
    });
}

fn hover_stress(c: Rc<Ctx>) {
    let hwnd = win::hwnd(&c.panel.window()).unwrap();
    let (r0, t0) = (REDRAWS.load(Ordering::Relaxed), win::cpu_secs());
    let start = std::time::Instant::now();
    let tick = Timer::default();
    let n = Cell::new(0u32);
    tick.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        let k = n.get();
        n.set(k + 1);
        // Sweep across rows 0..5 and back, the way a pointer skims the list.
        let x = 30 + ((k * 7) % 260) as i32;
        let y = 33 + 12 + ((k / 20) % 6) as i32 * 24;
        win::post_mouse(hwnd, win::M::Move, x, y);
    });
    after(10_000, move || {
        let dt = start.elapsed().as_secs_f64();
        let (r1, t1) = (REDRAWS.load(Ordering::Relaxed), win::cpu_secs());
        log(format!("hover-stress {dt:.1}s: redraws={} ({:.0}/s) cpu={:.1}% of one core", r1 - r0, (r1 - r0) as f64 / dt, (t1 - t0) / dt * 100.0));
        drop(tick);
        let _ = slint::quit_event_loop();
    });
}
