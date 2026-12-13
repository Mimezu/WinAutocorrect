//! The tray icon and its menu (WowHelper's `tray.rs`, adapted): a hidden window of class
//! `WinAutocorrectTray` on the main thread, `Shell_NotifyIcon` NIM_ADD then NIM_MODIFY only
//! when the shown state changes, `TaskbarCreated` re-adds the icon after an Explorer restart.
//! Icon states on / off / paused / incognito / problem. Left click toggles (a setting),
//! middle click pauses 1 h; the menu: On/Off, Pause 15 min / 1 h / until tomorrow, Off in
//! this app, Incognito, Recent corrections (click = revert, in memory only), Settings (the
//! window, `ui::open`), Open log, Quit. No timers: the pause expiry is a one-shot `SetTimer`
//! only while paused. "Learned" toasts are balloons.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::core::{Cmd, Shared};
use crate::icon::{self, Look};
use crate::log;
use crate::settings::TrayClick;
use crate::sys::single::TRAY_CLASS;

const WM_TRAY: u32 = WM_APP + 1;
/// `--toggle` from a second instance.
pub const WM_TRAY_TOGGLE: u32 = WM_APP + 2;
/// `--settings`, or a second plain start.
pub const WM_TRAY_SETTINGS: u32 = WM_APP + 3;
/// `--check-update` from a second instance.
pub const WM_TRAY_UPDATE: u32 = WM_APP + 20;
/// The engine thread changed the state: redraw.
pub const WM_TRAY_REFRESH: u32 = WM_APP + 4;
/// A toast waits in `Shared::toast`.
pub const WM_TRAY_TOAST: u32 = WM_APP + 7;
const TIMER_PAUSE: usize = 1;

const ID_TOGGLE: usize = 10;
const ID_PAUSE_15: usize = 11;
const ID_PAUSE_60: usize = 12;
const ID_PAUSE_TOMORROW: usize = 13;
const ID_RESUME: usize = 14;
const ID_OFF_IN_APP: usize = 15;
const ID_INCOGNITO: usize = 16;
const ID_SETTINGS: usize = 17;
const ID_LOG: usize = 18;
const ID_QUIT: usize = 19;
const ID_DOWNLOAD: usize = 20;
const ID_UPDATE: usize = 21;
const ID_RECENT: usize = 100;

struct State {
    shared: Arc<Shared>,
    shown: Option<(Look, String)>,
    icon: HICON,
    taskbar_created: u32,
}

static mut STATE: Option<State> = None;

#[allow(static_mut_refs)]
fn state() -> &'static mut State {
    // only touched from the tray thread
    unsafe { STATE.as_mut().unwrap() }
}

fn wide<const N: usize>(s: &str) -> [u16; N] {
    let mut out = [0u16; N];
    for (i, c) in s.encode_utf16().take(N - 1).enumerate() {
        out[i] = c;
    }
    out
}

/// The icon in one look, as a 32-bit icon at the small-icon size.
fn tray_icon(look: Look) -> HICON {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as usize;
    let rgba = icon::render_rgba(size, look);
    // premultiplied BGRA
    let mut px = vec![0u8; size * size * 4];
    for (d, s) in px.chunks_mut(4).zip(rgba.chunks(4)) {
        let a = s[3] as u32;
        d[0] = (s[2] as u32 * a / 255) as u8;
        d[1] = (s[1] as u32 * a / 255) as u8;
        d[2] = (s[0] as u32 * a / 255) as u8;
        d[3] = s[3];
    }
    unsafe {
        let color = CreateBitmap(size as i32, size as i32, 1, 32, Some(px.as_ptr().cast()));
        let mask_bits = vec![0u8; size.div_ceil(16) * 2 * size];
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, Some(mask_bits.as_ptr().cast()));
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

fn notify_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, uCallbackMessage: WM_TRAY, ..Default::default() }
}

fn refresh(hwnd: HWND, add: bool) {
    let st = state();
    let status = st.shared.status();
    let look = status.look();
    let mut tip = format!("WinAutocorrect\n{}", status.words());
    if let Some(e) = &status.hotkey_error {
        tip.push_str(&format!("\nShortcut: {e}"));
    }
    if status.acf_seen {
        tip.push('\n');
        tip.push_str(crate::core::ACF_NOTE);
    }
    if let Some(d) = st.shared.download.lock().ok().and_then(|d| d.words()) {
        tip.push('\n');
        tip.push_str(&d);
    }
    let key = (look, tip.clone());
    if !add && st.shown.as_ref() == Some(&key) {
        return;
    }
    st.shown = Some(key);
    let icon = tray_icon(look);
    let mut nid = notify_data(hwnd);
    nid.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
    nid.hIcon = icon;
    nid.szTip = wide(&tip);
    unsafe {
        let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &nid);
        if !st.icon.is_invalid() {
            let _ = DestroyIcon(st.icon);
        }
        // the pause expiry: one timer, only while paused
        let _ = KillTimer(Some(hwnd), TIMER_PAUSE);
        if let Some(t) = status.paused_until.filter(|t| std::time::Instant::now() < *t) {
            let ms = (t - std::time::Instant::now()).as_millis() as u32 + 50;
            SetTimer(Some(hwnd), TIMER_PAUSE, ms, None);
        }
    }
    st.icon = icon;
}

fn toast(hwnd: HWND) {
    let st = state();
    let Some((title, text)) = st.shared.toast.lock().ok().and_then(|mut t| t.take()) else { return };
    let mut nid = notify_data(hwnd);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
    nid.szInfoTitle = wide(&title);
    nid.szInfo = wide(&text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Milliseconds until the next local midnight.
pub fn until_tomorrow_ms() -> u64 {
    let t = unsafe { GetLocalTime() };
    let today = (t.wHour as u64 * 3600 + t.wMinute as u64 * 60 + t.wSecond as u64) * 1000 + t.wMilliseconds as u64;
    86_400_000 - today
}

fn show_menu(hwnd: HWND) {
    let st = state();
    let status = st.shared.status();
    let recent: Vec<_> = st.shared.recent.lock().map(|r| r.iter().cloned().collect()).unwrap_or_default();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(status.words()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_TOGGLE, if status.on { w!("Turn off") } else { w!("Turn on") });
        let _ = SetMenuDefaultItem(menu, ID_TOGGLE as u32, 0);
        if status.paused() {
            let _ = AppendMenuW(menu, MF_STRING, ID_RESUME, w!("Resume"));
        } else if let Ok(pause) = CreatePopupMenu() {
            let _ = AppendMenuW(pause, MF_STRING, ID_PAUSE_15, w!("15 minutes"));
            let _ = AppendMenuW(pause, MF_STRING, ID_PAUSE_60, w!("1 hour"));
            let _ = AppendMenuW(pause, MF_STRING, ID_PAUSE_TOMORROW, w!("Until tomorrow"));
            let flags = if status.on { MF_POPUP } else { MF_POPUP | MF_GRAYED };
            let _ = AppendMenuW(menu, flags, pause.0 as usize, w!("Pause"));
        }
        let off_label = if status.app.is_empty() { "Off in this app".to_string() } else { format!("Off in {}", status.app) };
        let off_flags = if status.app.is_empty() || status.app_off { MF_STRING | MF_GRAYED } else { MF_STRING };
        let _ = AppendMenuW(menu, off_flags, ID_OFF_IN_APP, &HSTRING::from(off_label));
        let _ = AppendMenuW(menu, if status.incognito { MF_STRING | MF_CHECKED } else { MF_STRING }, ID_INCOGNITO, w!("Incognito"));
        if let Ok(sub) = CreatePopupMenu() {
            if recent.is_empty() {
                let _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, w!("(none yet)"));
            } else {
                for (i, r) in recent.iter().enumerate() {
                    let _ = AppendMenuW(sub, MF_STRING, ID_RECENT + i, &HSTRING::from(format!("{} \u{2192} {}", r.typed, r.corrected)));
                }
                let _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
                let _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, w!("Click one to revert it"));
            }
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Recent corrections"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        if status.data_missing {
            let running = st.shared.download.lock().is_ok_and(|d| d.state == crate::sys::download::State::Running);
            let _ = AppendMenuW(menu, if running { MF_STRING | MF_GRAYED } else { MF_STRING }, ID_DOWNLOAD, if running { w!("Downloading data…") } else { w!("Download data…") });
        }
        let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, w!("Settings"));
        if crate::sys::update::possible() {
            let _ = AppendMenuW(menu, MF_STRING, ID_UPDATE, w!("Check for updates"));
        }
        let _ = AppendMenuW(menu, MF_STRING, ID_LOG, w!("Open log"));
        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, w!("Quit"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // (needed or the menu will not close when the user clicks elsewhere)
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
    }
}

fn open_path(path: &std::path::Path) {
    let p = HSTRING::from(path.as_os_str());
    unsafe {
        ShellExecuteW(None, w!("open"), &p, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Settings: the window, on its own thread (`ui::open`).
fn open_settings(shared: &Arc<Shared>) {
    crate::ui::open(shared, None);
}

fn click(shared: &Arc<Shared>) {
    let how = shared.settings.lock().map(|s| s.tray_click).unwrap_or_default();
    match how {
        TrayClick::Toggle => shared.send(Cmd::Toggle),
        TrayClick::Pause => shared.send(Cmd::Pause(3_600_000)),
        TrayClick::Settings => open_settings(shared),
    }
}

/// Remove the icon (on quit).
fn remove(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_PAUSE);
        let nid = notify_data(hwnd);
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == TIMER_PAUSE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_PAUSE);
            }
            state().shared.send(Cmd::Resume);
            LRESULT(0)
        }
        WM_TRAY => {
            let ev = (lp.0 & 0xFFFF) as u32;
            let shared = &state().shared;
            if ev == WM_LBUTTONUP {
                click(shared);
            } else if ev == WM_MBUTTONUP {
                shared.send(Cmd::Pause(3_600_000));
            } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                show_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_TRAY_REFRESH => {
            refresh(hwnd, false);
            LRESULT(0)
        }
        WM_TRAY_TOAST => {
            toast(hwnd);
            LRESULT(0)
        }
        WM_TRAY_TOGGLE => {
            state().shared.send(Cmd::Toggle);
            LRESULT(0)
        }
        WM_TRAY_SETTINGS => {
            open_settings(&state().shared);
            LRESULT(0)
        }
        WM_TRAY_UPDATE => {
            crate::sys::update::check_now(state().shared.clone());
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wp.0 & 0xFFFF;
            let shared = &state().shared;
            match id {
                ID_TOGGLE => shared.send(Cmd::Toggle),
                ID_PAUSE_15 => shared.send(Cmd::Pause(15 * 60_000)),
                ID_PAUSE_60 => shared.send(Cmd::Pause(60 * 60_000)),
                ID_PAUSE_TOMORROW => shared.send(Cmd::Pause(until_tomorrow_ms())),
                ID_RESUME => shared.send(Cmd::Resume),
                ID_OFF_IN_APP => shared.send(Cmd::OffInThisApp),
                ID_INCOGNITO => {
                    let on = !shared.status().incognito;
                    shared.send(Cmd::Incognito(on));
                }
                ID_SETTINGS => open_settings(shared),
                ID_DOWNLOAD => shared.send(Cmd::DownloadData),
                ID_UPDATE => crate::sys::update::check_now(shared.clone()),
                ID_LOG => open_path(&log::path()),
                ID_QUIT => unsafe { PostQuitMessage(0) },
                i if (ID_RECENT..ID_RECENT + 10).contains(&i) => shared.send(Cmd::Revert(i - ID_RECENT)),
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_ENDSESSION => {
            if wp.0 != 0 {
                crate::core::shutdown(&state().shared);
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        m if m == state().taskbar_created => {
            refresh(hwnd, true);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Post a message to the tray window from any thread.
pub fn post(shared: &Shared, msg: u32) {
    let h = shared.tray_hwnd.load(Ordering::Acquire);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

/// The tray on this thread: creates the window and the icon, runs the message loop until
/// Quit, removes the icon. Returns the exit code.
pub fn run(shared: Arc<Shared>) -> i32 {
    unsafe {
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        STATE = Some(State { shared: shared.clone(), shown: None, icon: HICON::default(), taskbar_created });
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: TRAY_CLASS, ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = match CreateWindowExW(WINDOW_EX_STYLE(0), TRAY_CLASS, w!("WinAutocorrect"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(hinst.into()), None) {
            Ok(h) => h,
            Err(e) => {
                crate::log!("tray window could not be created: {e}");
                return 2;
            }
        };
        shared.tray_hwnd.store(hwnd.0 as isize, Ordering::Release);
        refresh(hwnd, true);
        // a toast asked for before the icon existed (first run: data download, WoW import)
        toast(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        shared.tray_hwnd.store(0, Ordering::Release);
        remove(hwnd);
        msg.wParam.0 as i32
    }
}
