//! The few places the GUI needs the OS directly: monitors, activation without focus theft,
//! taskbar hiding, DWM transparency, the system theme. Windows implementations first, then
//! best-effort winit-based fallbacks so the module has one shape on every platform.

use super::logic::Rect;
use slint::ComponentHandle;

#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub rect: Rect,
    /// Work area (screen minus taskbar) height in physical px.
    pub work_h: i32,
    pub scale: f64,
    pub primary: bool,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };

    /// The native handle exists only once the event loop has run the window's creation.
    fn hwnd(w: &slint::Window) -> Option<HWND> {
        w.with_winit_window(|ww| match ww.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
            _ => None,
        })
        .flatten()
    }

    pub fn native_handle(w: &slint::Window) -> Option<isize> {
        hwnd(w).map(|h| h as isize)
    }

    fn set_noactivate(h: HWND, on: bool) {
        unsafe {
            let cur = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let bit = WS_EX_NOACTIVATE as isize;
            SetWindowLongPtrW(h, GWL_EXSTYLE, if on { cur | bit } else { cur & !bit });
        }
    }

    pub fn monitors(_: &slint::Window) -> Vec<Monitor> {
        unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> i32 {
            let out = &mut *(lp as *mut Vec<Monitor>);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(m, &mut info) != 0 {
                let (mut dx, mut dy) = (96u32, 96u32);
                GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                let r = info.rcMonitor;
                out.push(Monitor {
                    rect: (r.left, r.top, r.right - r.left, r.bottom - r.top),
                    work_h: info.rcWork.bottom - info.rcWork.top,
                    scale: dx as f64 / 96.0,
                    primary: info.dwFlags & 1 != 0,
                });
            }
            1
        }
        let mut out: Vec<Monitor> = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(cb),
                &mut out as *mut Vec<Monitor> as LPARAM,
            );
        }
        out
    }

    /// winit shows a window without activating it only the first time; later shows activate, which
    /// would pull focus from whatever the user is typing into. A SetWindowPos show under the
    /// no-activate flag makes the window visible first, so the `show()` after it has nothing left
    /// to activate.
    ///
    /// winit rewrites the extended style on every hide and show, dropping WS_EX_TOOLWINDOW, and the
    /// shell decides about a taskbar button at the moment the window turns visible. So the tool
    /// style goes back on before the SetWindowPos show and again after winit's restyle.
    pub fn show_passive<C: ComponentHandle>(c: &C) {
        let h = hwnd(c.window());
        if let Some(h) = h {
            hide_from_taskbar(c.window());
            set_noactivate(h, true);
            unsafe {
                SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
        let _ = c.show();
        if let Some(h) = h {
            set_noactivate(h, false);
            hide_from_taskbar(c.window());
        }
    }

    /// A plain SetForegroundWindow works right after the user clicked our tray icon or pressed our
    /// hotkey and does not touch the keyboard state; winit's `focus_window` injects an Alt tap to
    /// get the same permission, which some apps read as a menu key, so it is only the fallback.
    pub fn activate(w: &slint::Window) {
        use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
        if let Some(h) = hwnd(w) {
            if unsafe { SetForegroundWindow(h) } != 0 {
                return;
            }
        }
        w.with_winit_window(|ww| ww.focus_window());
    }

    /// Explorer adds a taskbar button on every show of a normal window, and winit's skip-taskbar
    /// call is undone by that, so the button flashed at each show. A tool window never gets one.
    /// Returns false while the native window does not exist yet.
    pub fn hide_from_taskbar(w: &slint::Window) -> bool {
        let Some(h) = hwnd(w) else {
            return false;
        };
        unsafe {
            let cur = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let want = (cur | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
            if want != cur {
                SetWindowLongPtrW(h, GWL_EXSTYLE, want);
            }
        }
        true
    }

    /// DWM drops a window's blur-behind state when composition restarts (sleep/resume, a display
    /// waking), and the transparent gutter around the panel then turns solid black.
    pub fn rearm_transparency(w: &slint::Window) {
        if let Some(h) = hwnd(w) {
            crate::platform::enable_transparency(h);
        }
    }

    pub fn system_is_dark() -> Option<bool> {
        let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
            .encode_utf16()
            .collect();
        let val: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
        let mut data = 1u32;
        let mut len = 4u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                &mut data as *mut u32 as *mut _,
                &mut len,
            )
        };
        (rc == 0).then_some(data == 0)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use slint::winit_030::WinitWindowAccessor;

    pub fn monitors(w: &slint::Window) -> Vec<Monitor> {
        w.with_winit_window(|ww| {
            ww.available_monitors()
                .enumerate()
                .map(|(i, m)| {
                    let (p, s) = (m.position(), m.size());
                    Monitor {
                        rect: (p.x, p.y, s.width as i32, s.height as i32),
                        work_h: s.height as i32,
                        scale: m.scale_factor(),
                        primary: i == 0,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
    }

    pub fn show_passive<C: ComponentHandle>(c: &C) {
        let _ = c.show();
    }

    pub fn activate(w: &slint::Window) {
        w.with_winit_window(|ww| ww.focus_window());
    }

    pub fn hide_from_taskbar(_: &slint::Window) -> bool {
        true
    }

    pub fn native_handle(_: &slint::Window) -> Option<isize> {
        None
    }

    pub fn rearm_transparency(_: &slint::Window) {}

    pub fn system_is_dark() -> Option<bool> {
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("defaults")
                .args(["read", "-g", "AppleInterfaceStyle"])
                .output()
                .ok()?;
            Some(String::from_utf8_lossy(&out.stdout).trim() == "Dark")
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    /// Opt this process out of macOS App Nap. Without it, once another app takes focus the OS
    /// throttles the run loop, so the dashboard's hover glow and live updates crawl while it sits
    /// in the background. The AllowingIdleSystemSleep variant exempts only this process; the Mac
    /// still sleeps normally when idle. The activity token must outlive the process, so it is
    /// leaked deliberately.
    #[cfg(target_os = "macos")]
    pub fn prevent_app_nap() {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
        let reason = NSString::from_str("Live Claude session status");
        let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            &reason,
        );
        std::mem::forget(token);
    }
}

/// The window a message box is owned by: an owned dialog always stays above it, so the always-on-top
/// dashboard keeps the dialog from opening behind other windows.
#[cfg(windows)]
struct Owner(isize);

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for Owner {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        use raw_window_handle::{RawWindowHandle, Win32WindowHandle, WindowHandle};
        let h = std::num::NonZeroIsize::new(self.0)
            .ok_or(raw_window_handle::HandleError::Unavailable)?;
        // The handle belongs to a live window of this process for as long as the dialog runs.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(h))) })
    }
}

#[cfg(windows)]
impl raw_window_handle::HasDisplayHandle for Owner {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        use raw_window_handle::{DisplayHandle, RawDisplayHandle, WindowsDisplayHandle};
        Ok(unsafe {
            DisplayHandle::borrow_raw(RawDisplayHandle::Windows(WindowsDisplayHandle::new()))
        })
    }
}

/// Blocking native message box with custom button labels, the same one the Tauri build showed
/// (tauri-plugin-dialog is a thin wrapper over rfd). Call from a worker thread. True when the
/// first button was chosen.
#[cfg(any(windows, target_os = "macos"))]
pub fn confirm(parent: Option<isize>, title: &str, text: &str, yes: &str, no: &str) -> bool {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut dialog = MessageDialog::new()
        .set_title(title)
        .set_description(text)
        .set_buttons(MessageButtons::OkCancelCustom(yes.into(), no.into()));
    #[cfg(windows)]
    if let Some(h) = parent {
        dialog = dialog.set_parent(&Owner(h));
    }
    #[cfg(not(windows))]
    let _ = parent;
    match dialog.show() {
        MessageDialogResult::Ok | MessageDialogResult::Yes => true,
        MessageDialogResult::Custom(label) => label == yes,
        _ => false,
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn confirm(_: Option<isize>, _: &str, _: &str, _: &str, _: &str) -> bool {
    false
}

pub use imp::*;
