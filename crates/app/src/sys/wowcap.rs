//! Grab the WoW link's strip (docs/WOW-LINK.md): the 22 × 2 physical pixels at the top-left
//! corner of the game window's client area, with one GDI `BitBlt` from the screen DC and one
//! `GetDIBits` into BGRA (WowHelper's `screen.rs`, the `Grabber`; never DXGI here). Windowed
//! and borderless work; exclusive full screen reads black, which decodes as "no link".
//! Coordinates are physical pixels: the process is per-monitor DPI aware from its first line
//! (`dpi_aware`, called in `app::run` before any window exists), so `ClientToScreen` and the
//! screen DC are not virtualised.
//! Nothing here reads text or logs anything; the decoder is the pure `crate::wowlink`.

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetForegroundWindow, IsIconic, IsWindow};

use crate::wowlink::{STRIP_H, STRIP_W};

/// Physical pixels everywhere (WowHelper's `dpi_aware`). Before any window is created; winit
/// asks for the same context later and ignores the "already set" answer.
pub fn dpi_aware() -> bool {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() }
}

/// Why a grab gave nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// The window is gone, minimised, or not the one in front any more.
    NotInFront,
    /// The client area is smaller than the strip (a minimised or odd window).
    ClientTooSmall,
    /// `BitBlt` or `GetDIBits` failed.
    Gdi,
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::NotInFront => write!(f, "window not in front"),
            CaptureError::ClientTooSmall => write!(f, "client area too small"),
            CaptureError::Gdi => write!(f, "GDI capture failed"),
        }
    }
}

/// The client area's top-left corner in screen pixels and its size, or None (gone, minimised).
pub fn client_rect(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        GetClientRect(hwnd, &mut rc).ok()?;
        let mut pt = POINT::default();
        if !ClientToScreen(hwnd, &mut pt).as_bool() {
            return None;
        }
        Some((pt.x, pt.y, rc.right - rc.left, rc.bottom - rc.top))
    }
}

/// A fixed-size region copied from the screen: BGRA rows, top-down. The DCs and the bitmap are
/// made once and reused (a grab is one `BitBlt` + one `GetDIBits`, about a millisecond).
pub struct Grabber {
    pub w: usize,
    pub h: usize,
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    info: BITMAPINFO,
    pub buf: Vec<u8>,
}

impl Grabber {
    pub fn new(w: usize, h: usize) -> Grabber {
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w as i32, h as i32);
            let old = SelectObject(mem, bmp.into());
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w as i32;
            info.bmiHeader.biHeight = -(h as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;
            Grabber { w, h, screen, mem, bmp, old, info, buf: vec![0; w * h * 4] }
        }
    }

    /// The strip's size.
    pub fn strip() -> Grabber {
        Grabber::new(STRIP_W, STRIP_H)
    }

    /// Copy `w` × `h` pixels whose top-left is at screen (x, y) into `buf`.
    pub fn grab(&mut self, x: i32, y: i32) -> bool {
        unsafe {
            if BitBlt(self.mem, 0, 0, self.w as i32, self.h as i32, Some(self.screen), x, y, SRCCOPY).is_err() {
                return false;
            }
            GetDIBits(self.mem, self.bmp, 0, self.h as u32, Some(self.buf.as_mut_ptr().cast()), &mut self.info, DIB_RGB_COLORS) == self.h as i32
        }
    }

    /// The strip at the client top-left of `hwnd`, which must be the window in front. On
    /// success `buf` holds the BGRA pixels.
    pub fn grab_strip(&mut self, hwnd: HWND) -> Result<&[u8], CaptureError> {
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() || fg != hwnd {
            return Err(CaptureError::NotInFront);
        }
        let (x, y, w, h) = client_rect(hwnd).ok_or(CaptureError::NotInFront)?;
        if w < self.w as i32 || h < self.h as i32 {
            return Err(CaptureError::ClientTooSmall);
        }
        if !self.grab(x, y) {
            return Err(CaptureError::Gdi);
        }
        Ok(&self.buf)
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grabber_is_made_and_freed_without_a_window() {
        // (no window of ours: the screen DC alone; the grab of a corner succeeds or not, but
        // nothing may crash, and the buffer keeps the strip's size)
        let mut g = Grabber::strip();
        assert_eq!(g.buf.len(), STRIP_W * STRIP_H * 4);
        let _ = g.grab(0, 0);
        assert_eq!(g.grab_strip(HWND::default()), Err(CaptureError::NotInFront));
        assert_eq!(CaptureError::Gdi.to_string(), "GDI capture failed");
    }
}
