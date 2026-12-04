//! The ghost-text overlay (01 §8.1, SPEC §7): a WS_POPUP window with
//! WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, drawn
//! by `UpdateLayeredWindow` from a premultiplied 32-bit DIB. Text is GDI (white on black into a
//! mask DIB, read as coverage) composed at ~50 % opacity, after WowHelper's notice card. It runs on
//! its own thread with a message pump; it never takes focus (SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
//! WM_NCHITTEST → HTTRANSPARENT) and never repaints on a timer.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

/// The sample the spike draws.
pub const SAMPLE: &str = "ghost words here";
/// Ghost opacity (of the text's own coverage).
const GHOST_ALPHA: f32 = 0.5;
/// Ghost colour (a mid grey reads on light and dark fields).
const GHOST_RGB: [f32; 3] = [110.0, 110.0, 110.0];

pub enum Msg {
    /// Show the sample at the caret: `x` = the caret's right edge, `y`/`h` the caret's top and
    /// height (screen px). `font_px`: the em size to use when known (from UIA font size), else
    /// derived from `h`. `font`: the host font family when known.
    Show { x: i32, y: i32, h: i32, font_px: Option<i32>, font: Option<String> },
    Hide,
    Quit,
}

/// What the overlay thread last did, for the self-check: (hwnd as isize, x, y, w, h, visible).
pub type State = std::sync::Arc<std::sync::Mutex<(isize, i32, i32, i32, i32, bool)>>;

pub struct Overlay {
    tx: Sender<Msg>,
    join: Option<std::thread::JoinHandle<()>>,
    pub state: State,
}

impl Overlay {
    pub fn start() -> Overlay {
        let (tx, rx) = channel();
        let state: State = Default::default();
        let st = state.clone();
        let join = std::thread::Builder::new().name("ghost-overlay".into()).spawn(move || run(rx, st)).ok();
        Overlay { tx, join, state }
    }

    pub fn show(&self, x: i32, y: i32, h: i32, font_px: Option<i32>, font: Option<String>) {
        let _ = self.tx.send(Msg::Show { x, y, h, font_px, font });
    }

    pub fn hide(&self) {
        let _ = self.tx.send(Msg::Hide);
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize), // never takes a click
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

struct Ghost {
    hwnd: HWND,
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u8,
    mask_dc: HDC,
    mask_bmp: HBITMAP,
    mask_bits: *mut u8,
    w: i32,
    h: i32,
    font: HFONT,
    font_key: (i32, String),
    /// What the bitmap holds: (font px, font name).
    drawn: Option<(i32, String)>,
    at: Option<(i32, i32)>,
    visible: bool,
}

impl Ghost {
    unsafe fn new(class: PCWSTR) -> Option<Ghost> {
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                w!("WinAutocorrect ghost"),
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
            let mask_dc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            Some(Ghost {
                hwnd,
                dc,
                bmp: HBITMAP::default(),
                bits: std::ptr::null_mut(),
                mask_dc,
                mask_bmp: HBITMAP::default(),
                mask_bits: std::ptr::null_mut(),
                w: 0,
                h: 0,
                font: HFONT::default(),
                font_key: (0, String::new()),
                drawn: None,
                at: None,
                visible: false,
            })
        }
    }

    unsafe fn dib(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u8)> {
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

    unsafe fn resize(&mut self, w: i32, h: i32) -> bool {
        unsafe {
            if self.w == w && self.h == h {
                return true;
            }
            for b in [self.bmp, self.mask_bmp] {
                if !b.is_invalid() {
                    let _ = DeleteObject(b.into());
                }
            }
            let Some((b, p)) = Ghost::dib(self.dc, w, h) else { return false };
            SelectObject(self.dc, b.into());
            (self.bmp, self.bits) = (b, p);
            let Some((b, p)) = Ghost::dib(self.mask_dc, w, h) else { return false };
            SelectObject(self.mask_dc, b.into());
            (self.mask_bmp, self.mask_bits) = (b, p);
            (self.w, self.h) = (w, h);
            self.drawn = None;
            true
        }
    }

    unsafe fn font(&mut self, px: i32, name: &str) {
        unsafe {
            if self.font_key.0 == px && self.font_key.1 == name {
                return;
            }
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
            let face = HSTRING::from(name);
            // ANTIALIASED (grey) rather than ClearType so one channel is the coverage
            self.font = CreateFontW(
                -px,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                PCWSTR(face.as_ptr()),
            );
            self.font_key = (px, name.to_string());
        }
    }

    /// Lay out and draw the sample at `px` → (width, height, text cell height).
    unsafe fn paint(&mut self, px: i32, name: &str) -> Option<(i32, i32)> {
        unsafe {
            self.font(px, name);
            SelectObject(self.mask_dc, self.font.into());
            let wide: Vec<u16> = SAMPLE.encode_utf16().collect();
            let mut ext = SIZE::default();
            let _ = GetTextExtentPoint32W(self.mask_dc, &wide, &mut ext);
            let pad = 2;
            let (w, h) = ((ext.cx + 2 * pad).max(4), (ext.cy + 2 * pad).max(4));
            if !self.resize(w, h) {
                return None;
            }
            if self.drawn.as_ref() == Some(&(px, name.to_string())) {
                return Some((w, h));
            }
            let n = (w * h * 4) as usize;
            std::slice::from_raw_parts_mut(self.mask_bits, n).fill(0);
            SetBkMode(self.mask_dc, TRANSPARENT);
            SelectObject(self.mask_dc, self.font.into());
            SetTextColor(self.mask_dc, COLORREF(0x00FF_FFFF));
            let _ = TextOutW(self.mask_dc, pad, pad, &wide);
            let _ = GdiFlush();
            let mask = std::slice::from_raw_parts(self.mask_bits, n);
            let out = std::slice::from_raw_parts_mut(self.bits, n);
            for i in (0..n).step_by(4) {
                let cov = mask[i + 1] as f32 / 255.0; // green channel = coverage
                let a = cov * GHOST_ALPHA;
                // premultiplied BGRA
                out[i] = (GHOST_RGB[2] * a) as u8;
                out[i + 1] = (GHOST_RGB[1] * a) as u8;
                out[i + 2] = (GHOST_RGB[0] * a) as u8;
                out[i + 3] = (a * 255.0) as u8;
            }
            self.drawn = Some((px, name.to_string()));
            Some((w, h))
        }
    }

    unsafe fn put(&mut self, x: i32, y: i32, repaint: bool) {
        unsafe {
            if !repaint && self.at == Some((x, y)) && self.visible {
                return;
            }
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let (dst, size, src) = (POINT { x, y }, SIZE { cx: self.w, cy: self.h }, POINT { x: 0, y: 0 });
            let _ = UpdateLayeredWindow(self.hwnd, None, Some(&dst), Some(&size), Some(self.dc), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
            self.at = Some((x, y));
            if !self.visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                self.visible = true;
            }
        }
    }

    unsafe fn hide(&mut self) {
        unsafe {
            if self.visible {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                self.visible = false;
            }
        }
    }
}

/// The em size for a caret of height `h`: carets span the line box, ~1.3 em for Segoe UI-class fonts.
pub fn font_px_from_caret(h: i32) -> i32 {
    ((h as f32) / 1.3).round().clamp(8.0, 96.0) as i32
}

fn run(rx: Receiver<Msg>, state: State) {
    unsafe {
        let class = w!("WinAutocorrectGhostOverlay");
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let Some(mut g) = Ghost::new(class) else { return };
        let publish = |g: &Ghost| {
            if let Ok(mut s) = state.lock() {
                let (x, y) = g.at.unwrap_or((0, 0));
                *s = (g.hwnd.0 as isize, x, y, g.w, g.h, g.visible);
            }
        };
        let mut msg = MSG::default();
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Msg::Show { x, y, h, font_px, font }) => {
                    let px = font_px.unwrap_or_else(|| font_px_from_caret(h));
                    let name = font.filter(|f| !f.is_empty() && f != "mixed" && f != "n/a" && f != "unknown").unwrap_or_else(|| "Segoe UI".into());
                    let repaint = g.drawn.as_ref() != Some(&(px, name.clone()));
                    if let Some((_, th)) = g.paint(px, &name) {
                        // left edge just right of the caret, centred on the caret's height
                        let yy = y + (h - th) / 2;
                        g.put(x + 1, yy, repaint);
                        publish(&g);
                    }
                }
                Ok(Msg::Hide) => {
                    g.hide();
                    publish(&g);
                }
                Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        g.hide();
        let _ = DestroyWindow(g.hwnd);
    }
}
