//! SendInput builders. Every INPUT carries a dwExtraInfo marker so the hook can tell our events apart.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::decode::{KeyPress, scan_of};

pub fn unicode_char(u: u16, up: bool, mark: usize) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: u,
                dwFlags: if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE },
                time: 0,
                dwExtraInfo: mark,
            },
        },
    }
}

/// Text as KEYEVENTF_UNICODE down/up pairs (surrogates included, one unit per event).
pub fn unicode_text(s: &str, mark: usize) -> Vec<INPUT> {
    let mut v = vec![];
    for u in s.encode_utf16() {
        v.push(unicode_char(u, false, mark));
        v.push(unicode_char(u, true, mark));
    }
    v
}

/// A virtual-key event (vk + its scan code), for control keys like Backspace.
pub fn vk_event(vk: u16, hkl: isize, up: bool, mark: usize) -> INPUT {
    let sc = scan_of(vk, hkl);
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if sc > 0xFF {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: (sc & 0xFF) as u16, dwFlags: flags, time: 0, dwExtraInfo: mark },
        },
    }
}

/// A scan-code event: what a real key press looks like to the system.
pub fn scan_event(vk: u16, hkl: isize, up: bool, mark: usize) -> INPUT {
    let sc = scan_of(vk, hkl);
    let mut flags = KEYEVENTF_SCANCODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if sc > 0xFF || matches!(VIRTUAL_KEY(vk), VK_RMENU | VK_RCONTROL | VK_INSERT | VK_DELETE | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_LWIN | VK_RWIN | VK_DIVIDE | VK_NUMLOCK) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: (sc & 0xFF) as u16, dwFlags: flags, time: 0, dwExtraInfo: mark } },
    }
}

/// Replay a held key exactly as it came: vk + scan + extended + up.
pub fn replay_event(vk: u32, scan: u32, flags: u32, up: bool, mark: usize) -> INPUT {
    let mut f = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if flags & 0x1 != 0 {
        f |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk as u16), wScan: (scan & 0xFF) as u16, dwFlags: f, time: 0, dwExtraInfo: mark },
        },
    }
}

/// One SendInput call. Returns the number of events the system accepted.
pub fn send(inputs: &[INPUT]) -> u32 {
    if inputs.is_empty() {
        return 0;
    }
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) }
}

/// The scan-code events for one key press with its modifiers: [mods down] key down, key up [mods up].
pub fn press_events(kp: KeyPress, hkl: isize, mark: usize) -> Vec<INPUT> {
    let mut v = vec![];
    if kp.altgr {
        v.push(scan_event(VK_RMENU.0, hkl, false, mark));
    }
    if kp.shift {
        v.push(scan_event(VK_LSHIFT.0, hkl, false, mark));
    }
    v.push(scan_event(kp.vk, hkl, false, mark));
    v.push(scan_event(kp.vk, hkl, true, mark));
    if kp.shift {
        v.push(scan_event(VK_LSHIFT.0, hkl, true, mark));
    }
    if kp.altgr {
        v.push(scan_event(VK_RMENU.0, hkl, true, mark));
    }
    v
}
