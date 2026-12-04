//! Out-of-context `SetWinEventHook` for foreground, focus and caret-location changes (01 §3.3,
//! §5.2). No DLL is injected; the callbacks run on the installing thread's message loop, so
//! that thread must pump messages. Each callback only forwards a small record to a channel.

use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Foreground,
    Focus,
    Caret,
}

#[derive(Debug, Clone, Copy)]
pub struct Event {
    pub kind: Kind,
    /// The HWND as an integer (HWND itself is not Send).
    pub hwnd: isize,
    pub at: Instant,
}

impl Event {
    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut core::ffi::c_void)
    }
}

static TX: OnceLock<Sender<Event>> = OnceLock::new();
/// Every callback the hooks delivered (including the cursor/window location changes we ignore):
/// proof that the out-of-context hook is alive even when nothing changes focus.
pub static RAW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

unsafe extern "system" fn proc(_hook: HWINEVENTHOOK, event: u32, hwnd: HWND, idobject: i32, _idchild: i32, _tid: u32, _time: u32) {
    RAW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let kind = match event {
        EVENT_SYSTEM_FOREGROUND => Kind::Foreground,
        EVENT_OBJECT_FOCUS => Kind::Focus,
        EVENT_OBJECT_LOCATIONCHANGE if idobject == OBJID_CARET.0 => Kind::Caret,
        _ => return,
    };
    if let Some(tx) = TX.get() {
        let _ = tx.send(Event { kind, hwnd: hwnd.0 as isize, at: Instant::now() });
    }
}

/// The installed hooks; unhooked on drop.
pub struct Hooks(Vec<HWINEVENTHOOK>);

impl Drop for Hooks {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

/// Install the three hooks on the calling thread (which must pump messages). Call once.
pub fn install() -> Option<(Hooks, Receiver<Event>)> {
    let (tx, rx) = channel();
    TX.set(tx).ok()?;
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let mut hooks = Vec::new();
    unsafe {
        for (lo, hi) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
        ] {
            let h = SetWinEventHook(lo, hi, None, Some(proc), 0, 0, flags);
            if h.is_invalid() {
                return None;
            }
            hooks.push(h);
        }
    }
    Some((Hooks(hooks), rx))
}
