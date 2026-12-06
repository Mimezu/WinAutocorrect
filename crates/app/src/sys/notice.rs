//! The on/off notice: a small card in the bottom-right corner of the screen the user is on
//! ("Autocorrect on" in the accent, "Autocorrect off" in grey, the shortcut under it), slid in
//! from the right, held, faded out. WowHelper's notice card (`W/src/overlay.rs`) in this app's
//! palette: a layered, click-through, topmost window that never takes focus, drawn in software
//! (GDI text read as coverage, composed into a premultiplied bitmap), on a thread of its own.
//! A new notice replaces the one on screen.
//! Pure parts (tested): the shape, the timeline. Doc: docs/APP.md §9.

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// What a notice says and in which colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub title: String,
    pub sub: String,
    pub on: bool,
}

static TX: OnceLock<Mutex<(Sender<Notice>, isize)>> = OnceLock::new();

/// Show a notice (the thread starts on first use).
pub fn show(title: &str, sub: &str, on: bool) {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel();
        let ev = unsafe { CreateEventW(None, false, false, None).map(|h| h.0 as isize).unwrap_or(0) };
        let _ = std::thread::Builder::new().name("notice".into()).spawn(move || run(rx, ev));
        Mutex::new((tx, ev))
    });
    if let Ok(tx) = tx.lock() {
        let _ = tx.0.send(Notice { title: title.into(), sub: sub.into(), on });
        if tx.1 != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(tx.1 as *mut _));
            }
        }
    }
}

// --- timeline (seconds) ---
const SLIDE: f32 = 0.16;
const HOLD_UNTIL: f32 = 1.5;
const FADE: f32 = 0.35;

/// At `t` seconds: (opacity 0-1, slide offset as a share of the slide distance), or None when done.
fn frame(t: f32) -> Option<(f32, f32)> {
    if t < SLIDE {
        let k = t / SLIDE;
        let ease = 1.0 - (1.0 - k).powi(3);
        Some((ease, 1.0 - ease))
    } else if t < HOLD_UNTIL {
        Some((1.0, 0.0))
    } else if t < HOLD_UNTIL + FADE {
        Some((1.0 - (t - HOLD_UNTIL) / FADE, 0.0))
    } else {
        None
    }
}

// --- look (the app's palette: ui/theme.rs) ---
pub(crate) const PANEL: [f32; 3] = [0x16 as f32, 0x16 as f32, 0x16 as f32];
pub(crate) const PANEL_A: f32 = 0.94;
pub(crate) const ACCENT: [f32; 3] = [0x9d as f32, 0x84 as f32, 0xe0 as f32];
const GREY: [f32; 3] = [0xa0 as f32, 0xa0 as f32, 0xa0 as f32];
pub(crate) const SUBTLE: [f32; 3] = [0x8c as f32, 0x8c as f32, 0x8c as f32];
const BORDER_A: f32 = 0.55;
/// The second line's size against the title's.
const SUB: f32 = 0.8;

/// How far outside a rounded rectangle `0..w` x `0..h` with corner radius r pixel (x, y) is
/// (negative inside), sampled at the pixel's centre.
pub(crate) fn rounded_dist(x: i32, y: i32, w: i32, h: i32, r: i32) -> f32 {
    let (px, py) = (x as f32 + 0.5 - w as f32 / 2.0, y as f32 + 0.5 - h as f32 / 2.0);
    let (hx, hy) = (w as f32 / 2.0 - r as f32, h as f32 / 2.0 - r as f32);
    let (dx, dy) = ((px.abs() - hx).max(0.0), (py.abs() - hy).max(0.0));
    let outside = (dx * dx + dy * dy).sqrt();
    let inside = (px.abs() - hx).max(py.abs() - hy).min(0.0);
    outside + inside - r as f32
}

/// The card's shape at a pixel: (the panel's coverage 0-1, the one-pixel border's coverage 0-1).
pub(crate) fn card_shape(d: f32) -> (f32, f32) {
    ((0.5 - d).clamp(0.0, 1.0), (1.0 - d.abs()).clamp(0.0, 1.0))
}

/// Compose one premultiplied BGRA pixel: panel, border, title coverage `t`, second-line coverage `u`.
pub(crate) fn compose(fill: f32, edge: f32, t: f32, u: f32, title: [f32; 3]) -> [u8; 4] {
    let mut a = fill * PANEL_A;
    let mut c = [PANEL[0] * a, PANEL[1] * a, PANEL[2] * a];
    let eb = edge * BORDER_A;
    for (k, ck) in c.iter_mut().enumerate() {
        *ck = title[k] * eb + *ck * (1.0 - eb);
    }
    a = eb + a * (1.0 - eb);
    for (k, ck) in c.iter_mut().enumerate() {
        *ck = title[k] * t + *ck * (1.0 - t);
    }
    a = t + a * (1.0 - t);
    for (k, ck) in c.iter_mut().enumerate() {
        *ck = SUBTLE[k] * u + *ck * (1.0 - u);
    }
    a = u + a * (1.0 - u);
    [c[2].min(255.0) as u8, c[1].min(255.0) as u8, c[0].min(255.0) as u8, (a * 255.0).min(255.0) as u8]
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

pub(crate) struct Card {
    pub(crate) hwnd: HWND,
    pub(crate) dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    pub(crate) bits: *mut u8,
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) visible: bool,
}

impl Card {
    pub(crate) unsafe fn new(class: windows::core::PCWSTR, title: windows::core::PCWSTR) -> Option<Card> {
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                title,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(inst.into()),
                None,
            )
            .ok()?;
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            Some(Card { hwnd, dc, bmp: HBITMAP::default(), old: HGDIOBJ::default(), bits: std::ptr::null_mut(), w: 0, h: 0, visible: false })
        }
    }

    pub(crate) unsafe fn dib(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u8)> {
        unsafe {
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            Some((bmp, bits as *mut u8))
        }
    }

    pub(crate) unsafe fn resize(&mut self, w: i32, h: i32) -> bool {
        unsafe {
            if (self.w, self.h) == (w, h) {
                return true;
            }
            if !self.bmp.is_invalid() {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.bmp.into());
                self.bmp = HBITMAP::default();
            }
            (self.w, self.h) = (0, 0);
            let Some((b, p)) = Card::dib(self.dc, w, h) else { return false };
            (self.old, self.bmp, self.bits) = (SelectObject(self.dc, b.into()), b, p);
            (self.w, self.h) = (w, h);
            true
        }
    }

    /// Lay out and draw a notice with a `px` title font -> the card's size.
    unsafe fn paint(&mut self, n: &Notice, px: i32) -> Option<(i32, i32)> {
        unsafe {
            let font = |p: i32| CreateFontW(-p, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32, w!("Segoe UI Semibold"));
            let (f_title, f_sub) = (font(px), font((px as f32 * SUB).round() as i32));
            // measure on a scratch DC
            let screen = GetDC(None);
            let mdc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            let measure = |f: HFONT, t: &[u16]| {
                SelectObject(mdc, f.into());
                let mut ext = SIZE::default();
                let _ = GetTextExtentPoint32W(mdc, t, &mut ext);
                (ext.cx, ext.cy)
            };
            let title: Vec<u16> = n.title.encode_utf16().collect();
            let sub: Vec<u16> = n.sub.encode_utf16().collect();
            let (tw, th) = measure(f_title, &title);
            let (sw, sh) = if sub.is_empty() { (0, 0) } else { measure(f_sub, &sub) };
            let pad = (px as f32 * 0.9).round() as i32;
            let vpad = (px as f32 * 0.55).round() as i32;
            let gap = if sub.is_empty() { 0 } else { (px as f32 * 0.1).round() as i32 };
            let (w, h) = (tw.max(sw) + 2 * pad, th + gap + sh + 2 * vpad);
            let ok = self.resize(w, h);
            // the words as coverage: the title in red, the second line in green, on black
            let mask = Card::dib(mdc, w, h);
            let out = if let (true, Some((mbmp, mbits))) = (ok, mask) {
                let mold = SelectObject(mdc, mbmp.into());
                let len = (w * h * 4) as usize;
                std::slice::from_raw_parts_mut(mbits, len).fill(0);
                SetBkMode(mdc, TRANSPARENT);
                SelectObject(mdc, f_title.into());
                SetTextColor(mdc, COLORREF(0x0000_00FF));
                let _ = TextOutW(mdc, pad, vpad, &title);
                if !sub.is_empty() {
                    SelectObject(mdc, f_sub.into());
                    SetTextColor(mdc, COLORREF(0x0000_FF00));
                    let _ = TextOutW(mdc, pad, vpad + th + gap, &sub);
                }
                let _ = GdiFlush();
                let m = std::slice::from_raw_parts(mbits, len);
                let o = std::slice::from_raw_parts_mut(self.bits, len);
                let colour = if n.on { ACCENT } else { GREY };
                let r = (px as f32 * 0.45) as i32;
                for y in 0..h {
                    for x in 0..w {
                        let i = ((y * w + x) * 4) as usize;
                        let (fill, edge) = card_shape(rounded_dist(x, y, w, h, r));
                        let px4 = compose(fill, edge, m[i + 2] as f32 / 255.0, m[i + 1] as f32 / 255.0, colour);
                        o[i..i + 4].copy_from_slice(&px4);
                    }
                }
                SelectObject(mdc, mold);
                let _ = DeleteObject(mbmp.into());
                Some((w, h))
            } else {
                None
            };
            let _ = DeleteDC(mdc);
            let _ = DeleteObject(f_title.into());
            let _ = DeleteObject(f_sub.into());
            out
        }
    }

    pub(crate) unsafe fn put(&mut self, x: i32, y: i32, opacity: f32) {
        unsafe {
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (opacity.clamp(0.0, 1.0) * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
            let (dst, size, src) = (POINT { x, y }, SIZE { cx: self.w, cy: self.h }, POINT { x: 0, y: 0 });
            let _ = UpdateLayeredWindow(self.hwnd, None, Some(&dst), Some(&size), Some(self.dc), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
            if !self.visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                self.visible = true;
            }
        }
    }

    pub(crate) unsafe fn hide(&mut self) {
        unsafe {
            if self.visible {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                self.visible = false;
            }
        }
    }
}

/// The work area of the monitor the user is on (the foreground window's) and its scale (1.0 = 96 dpi).
pub(crate) fn work_area() -> (RECT, f32) {
    unsafe {
        let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcWork, dx.max(48) as f32 / 96.0)
    }
}

fn run(rx: Receiver<Notice>, ev_raw: isize) {
    let Some(mut card) = (unsafe { Card::new(w!("WinAutocorrectNotice"), w!("WinAutocorrect notice")) }) else {
        if ev_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(ev_raw as *mut _));
            }
        }
        return;
    };
    // (the notice being shown, its start, where it rests, its slide distance)
    let mut cur: Option<(Instant, i32, i32, i32)> = None;
    let ev = HANDLE(ev_raw as *mut _);
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let wait = if cur.is_some() { Duration::from_millis(15) } else { Duration::from_secs(3600) };
        let wait_ms = wait.as_millis().min((u32::MAX - 1) as u128) as u32;
        if ev_raw != 0 {
            let handles = [ev];
            unsafe {
                let _ = MsgWaitForMultipleObjects(Some(&handles), false, wait_ms, QS_ALLINPUT);
            }
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        } else {
            std::thread::sleep(wait.min(Duration::from_millis(50)));
        }
        match rx.try_recv() {
            Ok(mut n) => {
                while let Ok(newer) = rx.try_recv() {
                    n = newer;
                }
                let (area, scale) = work_area();
                let px = (15.0 * scale).round() as i32;
                if let Some((w, h)) = unsafe { card.paint(&n, px) } {
                    let margin = (16.0 * scale).round() as i32;
                    let (x, y) = (area.right - margin - w, area.bottom - margin - h);
                    cur = Some((Instant::now(), x, y, (24.0 * scale).round() as i32));
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => break,
        }
        if let Some((t0, x, y, slide)) = cur {
            match frame(t0.elapsed().as_secs_f32()) {
                Some((opacity, off)) => unsafe { card.put(x + (off * slide as f32).round() as i32, y, opacity) },
                None => {
                    unsafe { card.hide() };
                    cur = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_timeline_slides_in_holds_and_fades() {
        assert_eq!(frame(0.0), Some((0.0, 1.0)), "starts clear, a slide away");
        let (o, off) = frame(SLIDE * 0.5).unwrap();
        assert!(o > 0.5 && off < 0.5, "eases out: mostly in by half the slide");
        assert_eq!(frame(1.0), Some((1.0, 0.0)), "held, in place");
        let (o, _) = frame(HOLD_UNTIL + FADE / 2.0).unwrap();
        assert!((o - 0.5).abs() < 0.01, "half faded halfway through the fade");
        assert_eq!(frame(HOLD_UNTIL + FADE + 0.01), None, "gone");
    }

    #[test]
    fn the_card_is_a_rounded_panel_with_a_border_and_coloured_words() {
        let (w, h, r) = (100, 40, 6);
        assert!(card_shape(rounded_dist(0, 0, w, h, r)).0 < 0.01, "the corner is clear");
        assert_eq!(card_shape(rounded_dist(50, 20, w, h, r)), (1.0, 0.0), "the middle is panel, no border");
        assert!(card_shape(rounded_dist(50, 0, w, h, r)).1 > 0.4, "the top edge is border");
        let panel = compose(1.0, 0.0, 0.0, 0.0, ACCENT);
        assert_eq!(panel[3], (PANEL_A * 255.0) as u8);
        let word = compose(1.0, 0.0, 1.0, 0.0, ACCENT);
        assert_eq!(word, [ACCENT[2] as u8, ACCENT[1] as u8, ACCENT[0] as u8, 255], "a title pixel is the accent, opaque (BGRA)");
        let sub = compose(1.0, 0.0, 0.0, 1.0, ACCENT);
        assert_eq!(sub[0], SUBTLE[2] as u8);
    }
}
