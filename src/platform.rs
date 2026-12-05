//! Hiding the window to the tray and bringing it back.
//!
//! GPUI can minimize a window but not hide it. Hiding takes the window off
//! the taskbar and Alt+Tab while keeping it alive, so reopening is instant.

use gpui::Window;

#[cfg(windows)]
mod imp {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindow};

    fn hwnd(window: &Window) -> Option<HWND> {
        // `Window` has an inherent `window_handle` too; this one is the raw OS handle.
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
            _ => None,
        }
    }

    pub fn hide(window: &Window) {
        if let Some(hwnd) = hwnd(window) {
            // SAFETY: the handle belongs to a live GPUI window on this thread.
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    pub fn show(window: &Window) {
        if let Some(hwnd) = hwnd(window) {
            // SAFETY: as above.
            let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
        }
        window.activate_window();
    }
}

#[cfg(not(windows))]
mod imp {
    use gpui::Window;

    pub fn hide(window: &Window) {
        window.minimize_window();
    }

    pub fn show(window: &Window) {
        window.activate_window();
    }
}

pub fn hide(window: &Window) {
    imp::hide(window);
}

pub fn show(window: &Window) {
    imp::show(window);
}
