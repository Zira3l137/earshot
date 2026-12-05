//! One Earshot at a time. Launching it again shows the running one's window.
//!
//! The first instance creates a named event and waits on it. A second
//! instance finds the event already exists, signals it and exits.

use std::thread;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows::core::w;

/// Returns `false` if another instance is running; it has been asked to show itself.
pub fn claim(on_show: impl Fn() + Send + 'static) -> bool {
    // SAFETY: plain Win32 calls; the name is a valid static string.
    let event = match unsafe { CreateEventW(None, false, false, w!("Local\\Earshot.ShowWindow")) } {
        Ok(event) => event,
        Err(err) => {
            log::warn!("single-instance check failed: {err}");
            return true;
        }
    };
    // SAFETY: reads this thread's last error, set by CreateEventW above.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: `event` is a valid handle we just opened.
        unsafe { SetEvent(event) }.ok();
        return false;
    }

    // The handle lives until the process exits. Raw pointers aren't Send, so pass it as a number.
    let raw = event.0 as usize;
    thread::Builder::new()
        .name("earshot-instance".into())
        .spawn(move || {
            let event = HANDLE(raw as *mut _);
            // SAFETY: the handle is never closed, so it stays valid for this thread.
            while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
                on_show();
            }
        })
        .map_err(|err| log::warn!("can't watch for other instances: {err}"))
        .ok();
    true
}
