//! Small Win32 helpers: process names, top-level window enumeration, DPI, timing.

use std::time::Instant;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::core::BOOL;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PWSTR;

static DPI_AWARE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Per-monitor DPI awareness, so UIA rectangles and our overlay share physical pixels.
pub fn set_dpi_aware() -> bool {
    let ok = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() };
    DPI_AWARE.store(ok, std::sync::atomic::Ordering::Relaxed);
    ok
}

pub fn set_dpi_aware_was() -> bool {
    DPI_AWARE.load(std::sync::atomic::Ordering::Relaxed)
}

/// The executable's file name (no path) for a process id; "?" when it can't be opened
/// (elevated processes) and "-" for pid 0.
pub fn process_name(pid: u32) -> String {
    if pid == 0 {
        return "-".into();
    }
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return "?".into();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return "?".into();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/']).next().unwrap_or("?").to_string()
    }
}

pub fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn window_tid(hwnd: HWND) -> u32 {
    unsafe { GetWindowThreadProcessId(hwnd, None) }
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok().map(|_| r) }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4).is_ok() && cloaked != 0
    }
}

/// A visible top-level window worth surveying.
#[derive(Debug, Clone)]
pub struct TopWindow {
    pub hwnd: HWND,
    pub pid: u32,
    pub process: String,
    pub class: String,
    pub title_len: usize,
    pub rect: RECT,
    /// Minimised (still surveyed: UIA answers for minimised windows).
    pub iconic: bool,
    /// Not visible or DWM-cloaked (only listed with `all`).
    pub hidden: bool,
}

struct EnumState {
    out: Vec<TopWindow>,
    all: bool,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let st = unsafe { &mut *(lparam.0 as *mut EnumState) };
    let out = &mut st.out;
    unsafe {
        let hidden = !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd);
        if hidden && !st.all {
            return BOOL(1);
        }
        let iconic = IsIconic(hwnd).as_bool();
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 {
            return BOOL(1);
        }
        let title_len = GetWindowTextLengthW(hwnd).max(0) as usize;
        if title_len == 0 {
            return BOOL(1);
        }
        let Some(rect) = window_rect(hwnd) else { return BOOL(1) };
        if rect.right - rect.left < 50 || rect.bottom - rect.top < 50 {
            return BOOL(1);
        }
        let pid = window_pid(hwnd);
        if pid == std::process::id() {
            return BOOL(1);
        }
        out.push(TopWindow { hwnd, pid, process: process_name(pid), class: class_name(hwnd), title_len, rect, iconic, hidden });
    }
    BOOL(1)
}

/// Every visible, titled, non-tool, non-cloaked top-level window, in Z order (front first).
/// `all`: hidden and cloaked windows too (suspended UWP apps such as Settings).
pub fn top_windows(all: bool) -> Vec<TopWindow> {
    let mut st = EnumState { out: Vec::new(), all };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut st as *mut _ as isize));
    }
    st.out
}

/// Milliseconds since `t0`, with two decimals.
pub fn ms(t0: Instant) -> f64 {
    (t0.elapsed().as_secs_f64() * 1e5).round() / 100.0
}

/// Time a closure: (result, milliseconds).
pub fn timed<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let t0 = Instant::now();
    let r = f();
    (r, ms(t0))
}

pub fn rect_str(r: &RECT) -> String {
    format!("({},{} {}x{})", r.left, r.top, r.right - r.left, r.bottom - r.top)
}
