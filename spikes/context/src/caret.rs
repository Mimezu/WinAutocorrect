//! The non-UIA rungs of the caret ladder (01 §5.3): `OBJID_CARET` through `IAccessible::accLocation`
//! and `GUITHREADINFO.rcCaret`.

use std::time::Instant;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Interface;

use crate::sys::ms;

/// Where a caret rectangle came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaretSource {
    /// UIA `GetCaretRange().GetBoundingRectangles()` (degenerate range answered directly).
    UiaCaret,
    /// UIA: the character before the caret, its right edge.
    UiaPrevChar,
    /// `AccessibleObjectFromWindow(OBJID_CARET)` + `accLocation`.
    Msaa,
    /// `GetGUIThreadInfo().rcCaret` + `ClientToScreen`.
    GuiThreadInfo,
    None,
}

impl CaretSource {
    pub fn short(self) -> &'static str {
        match self {
            CaretSource::UiaCaret => "uia-caret",
            CaretSource::UiaPrevChar => "uia-prevchar",
            CaretSource::Msaa => "objid-caret",
            CaretSource::GuiThreadInfo => "guithreadinfo",
            CaretSource::None => "none",
        }
    }
}

/// A caret rectangle in physical screen pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaretRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub source: CaretSource,
}

impl CaretRect {
    pub fn plausible(&self) -> bool {
        self.h > 0 && self.h < 400 && self.w >= 0 && self.w < 400 && self.x > -20000 && self.y > -20000
    }
}

/// What `GetGUIThreadInfo` says about the foreground thread.
#[derive(Debug, Clone, Copy)]
pub struct GuiInfo {
    pub hwnd_active: HWND,
    pub hwnd_focus: HWND,
    pub hwnd_caret: HWND,
    pub rc_caret: RECT,
    pub ms: f64,
}

pub fn gui_thread_info(tid: u32) -> Option<GuiInfo> {
    let t0 = Instant::now();
    let mut gi = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(tid, &mut gi).ok()? };
    Some(GuiInfo { hwnd_active: gi.hwndActive, hwnd_focus: gi.hwndFocus, hwnd_caret: gi.hwndCaret, rc_caret: gi.rcCaret, ms: ms(t0) })
}

/// Rung 3: the Win32 system caret, in screen pixels.
pub fn caret_from_gui(gi: &GuiInfo) -> Option<CaretRect> {
    if gi.hwnd_caret.is_invalid() {
        return None;
    }
    let mut p = POINT { x: gi.rc_caret.left, y: gi.rc_caret.top };
    unsafe {
        if !ClientToScreen(gi.hwnd_caret, &mut p).as_bool() {
            return None;
        }
    }
    let r = CaretRect {
        x: p.x,
        y: p.y,
        w: gi.rc_caret.right - gi.rc_caret.left,
        h: gi.rc_caret.bottom - gi.rc_caret.top,
        source: CaretSource::GuiThreadInfo,
    };
    r.plausible().then_some(r)
}

/// Rung 2: `OBJID_CARET` on `hwnd`. Returns (rect, ms) or (None, ms).
pub fn caret_from_msaa(hwnd: HWND) -> (Option<CaretRect>, f64) {
    let t0 = Instant::now();
    if hwnd.is_invalid() {
        return (None, 0.0);
    }
    unsafe {
        let mut raw: *mut core::ffi::c_void = core::ptr::null_mut();
        if AccessibleObjectFromWindow(hwnd, OBJID_CARET.0 as u32, &IAccessible::IID, &mut raw).is_err() || raw.is_null() {
            return (None, ms(t0));
        }
        let acc = IAccessible::from_raw(raw);
        let child = crate::uia::variant_i4(CHILDID_SELF as i32);
        let (mut l, mut t, mut w, mut h) = (0i32, 0i32, 0i32, 0i32);
        if acc.accLocation(&mut l, &mut t, &mut w, &mut h, &child).is_err() {
            return (None, ms(t0));
        }
        let r = CaretRect { x: l, y: t, w, h, source: CaretSource::Msaa };
        (r.plausible().then_some(r), ms(t0))
    }
}
