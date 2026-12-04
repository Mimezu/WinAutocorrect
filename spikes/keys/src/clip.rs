//! Clipboard text get/set (WowHelper's pattern), for the manual paste method.

use std::time::Duration;
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;

const CF_UNICODETEXT: u32 = 13;

fn open() -> bool {
    for _ in 0..10 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// The clipboard's text, or None (no text on it, or busy).
pub fn text() -> Option<String> {
    if !open() {
        return None;
    }
    let out = unsafe {
        (|| {
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let n = GlobalSize(g) / 2;
            let s = std::slice::from_raw_parts(p, n);
            let end = s.iter().position(|&c| c == 0).unwrap_or(n);
            let text = String::from_utf16_lossy(&s[..end]);
            let _ = GlobalUnlock(g);
            Some(text)
        })()
    };
    let _ = unsafe { CloseClipboard() };
    out
}

pub fn set(text: &str) -> Result<(), String> {
    if !open() {
        return Err("clipboard busy".into());
    }
    let r = unsafe {
        (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| e.to_string())?;
            if text.is_empty() {
                return Ok(());
            }
            let w: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            let g = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2).map_err(|e| e.to_string())?;
            let p = GlobalLock(g) as *mut u16;
            if p.is_null() {
                return Err("clipboard: no memory".into());
            }
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            let _ = GlobalUnlock(g);
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(g.0))).map_err(|e| e.to_string())?;
            Ok(())
        })()
    };
    let _ = unsafe { CloseClipboard() };
    r
}
