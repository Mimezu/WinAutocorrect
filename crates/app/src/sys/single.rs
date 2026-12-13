//! One instance per user (WowHelper's): a named mutex, and messages to the running one's
//! tray window: `--quit` (WM_CLOSE), `--toggle`, `--settings` (a second plain start wakes it).

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
use windows::core::w;

pub const TRAY_CLASS: windows::core::PCWSTR = w!("WinAutocorrectTray");

/// True if this is the only instance. The mutex handle is kept for the process's life.
pub fn acquire() -> bool {
    unsafe {
        let ok = CreateMutexW(None, true, w!("Local\\WinAutocorrect.single")).is_ok();
        ok && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// The running instance's tray window.
pub fn running() -> Option<HWND> {
    unsafe { FindWindowW(TRAY_CLASS, None).ok().filter(|h| !h.0.is_null()) }
}

fn post(msg: u32) -> bool {
    match running() {
        Some(h) => unsafe { PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0)).is_ok() },
        None => false,
    }
}

pub fn quit_running() -> bool {
    post(WM_CLOSE)
}

pub fn toggle_running() -> bool {
    post(crate::tray::WM_TRAY_TOGGLE)
}

pub fn check_update_running() -> bool {
    post(crate::tray::WM_TRAY_UPDATE)
}

pub fn settings_running() -> bool {
    post(crate::tray::WM_TRAY_SETTINGS)
}
