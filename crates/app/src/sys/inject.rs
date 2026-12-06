//! SendInput builders (spikes/keys/src/inject.rs). Every INPUT carries a dwExtraInfo marker so
//! the hook can tell our events apart. One `SendInput` per correction: Backspace × n as virtual
//! keys, the new tail as `KEYEVENTF_UNICODE`, the boundary replayed as its real key.

use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::sys::hook::{MARK_OURS, MARK_PROBE, VK_PROBE};
use crate::sys::layout::scan_of;

pub fn unicode_char(u: u16, up: bool, mark: usize) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: u, dwFlags: if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE }, time: 0, dwExtraInfo: mark },
        },
    }
}

/// Text as KEYEVENTF_UNICODE down/up pairs (surrogates included, one unit per event).
pub fn unicode_text(s: &str, mark: usize, out: &mut Vec<INPUT>) {
    for u in s.encode_utf16() {
        out.push(unicode_char(u, false, mark));
        out.push(unicode_char(u, true, mark));
    }
}

/// Text with `\n` emitted as `VK_RETURN` down/up (skipping `\r`), and everything else as
/// `KEYEVENTF_UNICODE`. Used by Undo and sentence fixes so newlines are not dropped.
pub fn text_with_newlines(s: &str, hkl: isize, mark: usize, out: &mut Vec<INPUT>) {
    for ch in s.chars() {
        if ch == '\r' {
            continue;
        }
        if ch == '\n' {
            out.push(vk_event(VK_RETURN.0, hkl, false, mark));
            out.push(vk_event(VK_RETURN.0, hkl, true, mark));
        } else {
            let mut buf = [0u16; 2];
            for &u in ch.encode_utf16(&mut buf).iter() {
                out.push(unicode_char(u, false, mark));
                out.push(unicode_char(u, true, mark));
            }
        }
    }
}

/// Release any physically held modifier keys (`Ctrl`, `Alt`, `Shift`) before injecting `VK_BACK`
/// so e.g. `AltGr + Backspace` does not fire `Ctrl+Backspace` and delete whole words.
pub fn release_held_mods(hkl: isize, out: &mut Vec<INPUT>) -> Vec<u16> {
    let candidates = [VK_LCONTROL.0, VK_RCONTROL.0, VK_LMENU.0, VK_RMENU.0, VK_LSHIFT.0, VK_RSHIFT.0];
    let mut down = Vec::new();
    for vk in candidates {
        if unsafe { (GetAsyncKeyState(vk as i32) as u16) & 0x8000 != 0 } {
            out.push(vk_event(vk, hkl, true, MARK_OURS));
            down.push(vk);
        }
    }
    down
}

/// Restore modifier keys previously released by `release_held_mods`.
pub fn restore_held_mods(mods: &[u16], hkl: isize, out: &mut Vec<INPUT>) {
    for &vk in mods {
        out.push(vk_event(vk, hkl, false, MARK_OURS));
    }
}

/// A virtual-key event (vk + its scan code), for control keys like Backspace.
pub fn vk_event(vk: u16, hkl: isize, up: bool, mark: usize) -> INPUT {
    let sc = scan_of(vk, hkl);
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if sc > 0xFF {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: (sc & 0xFF) as u16, dwFlags: flags, time: 0, dwExtraInfo: mark } } }
}

/// Replay a key exactly as the hook saw it: vk + scan + extended + up.
pub fn replay_event(vk: u32, scan: u32, extended: bool, up: bool, mark: usize) -> INPUT {
    let mut f = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if extended {
        f |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk as u16), wScan: (scan & 0xFF) as u16, dwFlags: f, time: 0, dwExtraInfo: mark } } }
}

/// Backspace × n (down/up pairs), marked ours.
pub fn backspaces(n: usize, hkl: isize, out: &mut Vec<INPUT>) {
    for _ in 0..n {
        out.push(vk_event(VK_BACK.0, hkl, false, MARK_OURS));
        out.push(vk_event(VK_BACK.0, hkl, true, MARK_OURS));
    }
}

/// One SendInput call. Returns the number of events the system accepted.
pub fn send(inputs: &[INPUT]) -> u32 {
    if inputs.is_empty() {
        return 0;
    }
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) }
}

/// The liveness probe: a key-up of an unassigned VK, marked, types nothing (M0-keys §5).
pub fn probe() -> u32 {
    send(&[vk_event(VK_PROBE, 0, true, MARK_PROBE)])
}

/// The window in front, as an integer (0 = none).
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}
