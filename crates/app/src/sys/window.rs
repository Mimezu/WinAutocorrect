//! Win32 helpers for the settings window (Mosaic's `main.rs` and `sys/mod.rs`, WowHelper's
//! `ui/mod.rs`): the dark title bar, the early dark paint before the GPU is up, the DPI subclass
//! that keeps a window's pixel size when it crosses monitors, the move/size watch so paints
//! never wait in Present during a drag, the process's working set, and ShellExecute "open".

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HWND;
use windows::core::{HSTRING, PCWSTR, w};

/// Dark title bar (Windows 10 2004+ / 11) in the SURFACE colour.
pub fn dark_title_bar(hwnd: HWND) {
    use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    unsafe {
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
        let color: u32 = 0x000f0f0f; // COLORREF 0x00BBGGRR: SURFACE
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &color as *const _ as _, 4);
    }
}

/// The window class gets a background brush in the BG colour, so the very first, pre-GPU
/// paint is dark rather than white.
pub fn early_paint(hwnd: HWND) {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows::Win32::UI::WindowsAndMessaging::{GCLP_HBRBACKGROUND, SetClassLongPtrW};
    unsafe {
        let brush = CreateSolidBrush(COLORREF(0x00080808));
        SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush.0 as isize);
    }
}

/// Crossing to a monitor with another scale changes nothing about the window: no resize, no
/// jump. Windows proposes a new rect (scaled size, shifted position) with WM_DPICHANGED, and
/// winit sizes and places the window from it; straddling two monitors, that ping-pongs and the
/// window grows / shrinks / wanders. Here the proposal is replaced by the window's current rect
/// before winit sees it (winit still updates the scale; the app keeps the pixel size on
/// ScaleFactorChanged). Mosaic's `keep_rect_on_dpi_change`, without its maximize-cap part.
pub fn keep_rect_on_dpi_change(h: HWND) {
    use windows::Win32::Foundation::{LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn sub(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
        unsafe {
            if msg == WM_DPICHANGED {
                let (mut r, mut c0) = (RECT::default(), RECT::default());
                if GetWindowRect(h, &mut r).is_ok() && GetClientRect(h, &mut c0).is_ok() {
                    let mut suggested = r;
                    let res = DefSubclassProc(h, msg, wp, LPARAM(&mut suggested as *mut RECT as isize));
                    // whatever winit did (during Windows' own drag loop its size request can be
                    // missed): the client area keeps its exact pixel size, the window its corner
                    let (mut r1, mut c1) = (RECT::default(), RECT::default());
                    let _ = GetWindowRect(h, &mut r1);
                    let _ = GetClientRect(h, &mut c1);
                    let (dw, dh) = (c0.right - c1.right, c0.bottom - c1.bottom);
                    if dw != 0 || dh != 0 || (r1.left, r1.top) != (r.left, r.top) {
                        let _ = SetWindowPos(h, None, r.left, r.top, r1.right - r1.left + dw, r1.bottom - r1.top + dh, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                    return res;
                }
            }
            DefSubclassProc(h, msg, wp, lp)
        }
    }
    unsafe {
        let _ = SetWindowSubclass(h, Some(sub), 1, 0);
    }
}

/// The window is being moved or sized (Windows' move loop, between WM_ENTERSIZEMOVE and
/// WM_EXITSIZEMOVE): paints then never wait in Present.
pub static MOVING: AtomicBool = AtomicBool::new(false);

pub fn watch_moves(hwnd: HWND) {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE};
    unsafe extern "system" fn sub(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
        unsafe {
            match msg {
                WM_ENTERSIZEMOVE => MOVING.store(true, Ordering::Relaxed),
                WM_EXITSIZEMOVE => {
                    MOVING.store(false, Ordering::Relaxed);
                    // a frame dropped during the move: paint the latest once it ends
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
                }
                _ => {}
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
    }
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(sub), 2, 0);
    }
}

/// Our process's working set and private bytes, in MB.
pub fn memory_mb() -> (f64, f64) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast(), size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32).is_ok() };
    if !ok {
        return (0.0, 0.0);
    }
    (c.WorkingSetSize as f64 / 1_048_576.0, c.PrivateUsage as f64 / 1_048_576.0)
}

/// Open a file or folder with its default program (the data folder, the log, words.txt).
pub fn open_path(path: &std::path::Path) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let p = HSTRING::from(path.as_os_str());
    unsafe {
        ShellExecuteW(None, w!("open"), &p, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Show a file selected in Explorer.
pub fn reveal_path(path: &std::path::Path) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let args = HSTRING::from(format!("/select,\"{}\"", path.display()));
    unsafe {
        ShellExecuteW(None, w!("open"), w!("explorer.exe"), &args, PCWSTR::null(), SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_working_set_reads() {
        let (ws, private) = super::memory_mb();
        assert!(ws > 0.0 && private > 0.0);
    }
}
