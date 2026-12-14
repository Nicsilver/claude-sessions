use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::WinitWindowAccessor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn hwnd(w: &slint::Window) -> Option<HWND> {
    w.with_winit_window(|ww| match ww.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    })
    .flatten()
}

fn add_ex(w: &slint::Window, bits: u32) {
    if let Some(h) = hwnd(w) {
        unsafe {
            let cur = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, cur | bits as isize);
        }
    }
}

// Test windows must never take focus from whatever the user is doing.
pub fn make_noactivate(w: &slint::Window) {
    add_ex(w, WS_EX_NOACTIVATE);
}

pub fn make_noactivate_tool(w: &slint::Window) {
    add_ex(w, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW);
}

pub fn activate(w: &slint::Window) {
    if let Some(h) = hwnd(w) {
        unsafe {
            let cur = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, cur & !(WS_EX_NOACTIVATE as isize));
            SetForegroundWindow(h);
        }
    }
}

fn exe_of(pid: u32) -> String {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut n);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn foreground_is_wow() -> bool {
    unsafe {
        let h = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        let exe = exe_of(pid);
        let name = exe.rsplit('\\').next().unwrap_or("").to_lowercase();
        name.starts_with("wow")
    }
}

pub fn foreground_is_window(w: &slint::Window) -> bool {
    unsafe { hwnd(w).is_some_and(|h| GetForegroundWindow() == h) }
}

pub enum M { Move, LDown, LUp, MDown, MUp, RDown, RUp }

pub fn post_mouse(h: HWND, m: M, x: i32, y: i32) {
    let (msg, w): (u32, usize) = match m {
        M::Move => (WM_MOUSEMOVE, 0),
        M::LDown => (WM_LBUTTONDOWN, 1),
        M::LUp => (WM_LBUTTONUP, 0),
        M::MDown => (WM_MBUTTONDOWN, 0x10),
        M::MUp => (WM_MBUTTONUP, 0),
        M::RDown => (WM_RBUTTONDOWN, 2),
        M::RUp => (WM_RBUTTONUP, 0),
    };
    let lp = ((y as u32 & 0xFFFF) << 16 | (x as u32 & 0xFFFF)) as isize;
    unsafe { PostMessageW(h, msg, w as WPARAM, lp as LPARAM) };
}

pub fn post_key(h: HWND, vk: u32) {
    unsafe {
        PostMessageW(h, WM_KEYDOWN, vk as WPARAM, 0x0001_0001);
        PostMessageW(h, WM_KEYUP, vk as WPARAM, 0xC001_0001u32 as isize);
    }
}

pub enum T { Left, Right }

/// The tray-icon and global-hotkey crates use fixed class names that other apps built on the same
/// crates (including the installed widget) share, so only windows of this thread are considered.
fn find_own(class: &str) -> HWND {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    struct Ctx { class: Vec<u16>, found: HWND }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> i32 {
        let ctx = &mut *(lp as *mut Ctx);
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, buf.as_mut_ptr(), 64) as usize;
        if buf[..n] == ctx.class[..] {
            ctx.found = h;
            return 0;
        }
        1
    }
    let mut ctx = Ctx { class: class.encode_utf16().collect(), found: std::ptr::null_mut() };
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(cb), &mut ctx as *mut Ctx as LPARAM) };
    ctx.found
}

pub fn post_tray(t: T) {
    let h = find_own("tray_icon_app");
    let l = match t { T::Left => WM_LBUTTONUP, T::Right => WM_RBUTTONUP };
    unsafe { PostMessageW(h, 6002, 0, l as LPARAM) };
}

pub fn post_hotkey(id: u32) {
    let h = find_own("global_hotkey_app");
    unsafe { PostMessageW(h, WM_HOTKEY, id as WPARAM, 0) };
}

pub fn grab(x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, w, h);
        let old = SelectObject(mem, bmp as _);
        BitBlt(mem, 0, 0, w, h, dc, x, y, SRCCOPY | CAPTUREBLT);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        GetDIBits(mem, bmp, 0, h as u32, buf.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), dc);
        buf
    }
}

pub fn capture_bmp(x: i32, y: i32, w: i32, h: i32, path: &str) {
    let buf = grab(x, y, w, h);
    let mut out = Vec::with_capacity(54 + buf.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + buf.len()) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&(-h).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(&buf);
    let _ = std::fs::write(path, out);
}

fn near(p: &[u8], rgb: (u8, u8, u8), tol: i32) -> bool {
    (p[2] as i32 - rgb.0 as i32).abs() <= tol && (p[1] as i32 - rgb.1 as i32).abs() <= tol && (p[0] as i32 - rgb.2 as i32).abs() <= tol
}

/// Grabs the window area as fast as possible and counts frames in which the transparent gutter
/// is not the backdrop colour, or the header area is not the panel colour.
pub fn capture_loop(r: (i32, i32, i32, i32), stop: Arc<AtomicBool>) -> (u32, u32, u32, String) {
    let (x, y, w, h) = r;
    let (mut frames, mut bad_side, mut bad_panel) = (0, 0, 0);
    let mut worst = String::new();
    while !stop.load(Ordering::Relaxed) {
        let b = grab(x, y, w, h);
        frames += 1;
        let px = |cx: i32, cy: i32| &b[((cy * w + cx) * 4) as usize..][..4];
        let mut side_bad = false;
        for cy in 0..h {
            for cx in [1, w - 2] {
                if !near(px(cx, cy), (0xD8, 0x3A, 0x8C), 12) {
                    side_bad = true;
                    if worst.is_empty() {
                        let p = px(cx, cy);
                        worst = format!("first bad gutter px at ({cx},{cy}) = rgb({},{},{})", p[2], p[1], p[0]);
                    }
                    break;
                }
            }
            if side_bad {
                break;
            }
        }
        if side_bad {
            bad_side += 1;
        }
        if !near(px(45, 14), (0x10, 0x10, 0x12), 6) {
            bad_panel += 1;
            if worst.is_empty() {
                let p = px(45, 14);
                worst = format!("bad panel px = rgb({},{},{})", p[2], p[1], p[0]);
            }
        }
    }
    (frames, bad_side, bad_panel, worst)
}

pub fn foreground_desc(w: &slint::Window) -> String {
    unsafe {
        let h = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        let exe = exe_of(pid);
        let name = exe.rsplit('\\').next().unwrap_or("").to_string();
        format!("{name} (ours: {})", hwnd(w).is_some_and(|x| x == h))
    }
}

/// Slint's show() ends in ShowWindow(SW_SHOW), which activates; WS_EX_NOACTIVATE makes that a
/// plain show for the duration of the call.
pub fn show_passive<C: slint::ComponentHandle>(c: &C) {
    let w = c.window();
    let h = hwnd(w);
    if let Some(h) = h {
        unsafe {
            let cur = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, cur | WS_EX_NOACTIVATE as isize);
        }
    }
    c.show().unwrap();
    if let Some(h) = h {
        unsafe {
            let cur = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, cur & !(WS_EX_NOACTIVATE as isize));
        }
    }
}

pub fn idle_secs() -> f64 {
    unsafe {
        let mut l = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        GetLastInputInfo(&mut l);
        (windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(l.dwTime)) as f64 / 1000.0
    }
}

fn mouse_input(flags: u32) {
    unsafe {
        let mut i: INPUT = std::mem::zeroed();
        i.r#type = INPUT_MOUSE;
        i.Anonymous.mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        SendInput(1, &i, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Physical press on the header, a slow move, release; the cursor is put back afterwards.
pub fn real_drag(x: i32, y: i32, dx: i32, dy: i32) {
    unsafe {
        let mut old = std::mem::zeroed();
        GetCursorPos(&mut old);
        SetCursorPos(x, y);
        std::thread::sleep(std::time::Duration::from_millis(150));
        mouse_input(MOUSEEVENTF_LEFTDOWN);
        std::thread::sleep(std::time::Duration::from_millis(150));
        for k in 1..=15 {
            SetCursorPos(x + dx * k / 15, y + dy * k / 15);
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        mouse_input(MOUSEEVENTF_LEFTUP);
        std::thread::sleep(std::time::Duration::from_millis(200));
        SetCursorPos(old.x, old.y);
    }
}

pub fn cpu_secs() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    unsafe {
        let (mut c, mut e, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
        t(k) + t(u)
    }
}

pub fn raise_topmost(w: &slint::Window) {
    if let Some(h) = hwnd(w) {
        unsafe { SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

pub fn exstyle_desc(w: &slint::Window) -> String {
    let Some(h) = hwnd(w) else { return "no hwnd".into() };
    let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32;
    let flag = |b: u32, n: &'static str| if ex & b != 0 { n } else { "" };
    format!(
        "{} {} {} {} {}",
        flag(WS_EX_TOPMOST, "TOPMOST"),
        flag(WS_EX_TOOLWINDOW, "TOOLWINDOW"),
        flag(WS_EX_APPWINDOW, "APPWINDOW"),
        flag(WS_EX_NOACTIVATE, "NOACTIVATE"),
        flag(WS_EX_NOREDIRECTIONBITMAP, "NOREDIRECTIONBITMAP")
    )
}

/// Debug listing of every top-level window this process owns.
pub fn list_own_windows() -> Vec<String> {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    struct Ctx { pid: u32, out: Vec<String> }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> i32 {
        let ctx = &mut *(lp as *mut Ctx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == ctx.pid {
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, cls.as_mut_ptr(), 64) as usize;
            let mut title = [0u16; 64];
            let m = GetWindowTextW(h, title.as_mut_ptr(), 64) as usize;
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            ctx.out.push(format!(
                "{:?} class={} title={} visible={} ex={:#x} owner={:?}",
                h,
                String::from_utf16_lossy(&cls[..n]),
                String::from_utf16_lossy(&title[..m]),
                IsWindowVisible(h),
                ex,
                GetWindow(h, GW_OWNER)
            ));
        }
        1
    }
    let mut ctx = Ctx { pid: unsafe { GetCurrentProcessId() }, out: vec![] };
    unsafe { EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM) };
    ctx.out
}

/// winit applies skip_taskbar when the window is created, but Explorer adds the button again when
/// the window is first shown, so it has to be (re)applied once the window is visible.
pub fn skip_taskbar(w: &slint::Window) {
    use slint::winit_030::winit::platform::windows::WindowExtWindows;
    w.with_winit_window(|ww| ww.set_skip_taskbar(true));
}
