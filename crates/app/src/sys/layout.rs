//! Learns a keyboard layout's dead keys and compositions from the layout itself with
//! `ToUnicodeEx` flag 0 (spikes/keys/src/decode.rs, M0-keys §2.1): on a worker thread, never
//! in the hook, because flag 0 writes the kernel's dead-key state that the app in front shares.
//! ~6-10 ms per layout, once per HKL. Also maps an HKL to the engine's `Layout`.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::compose::DeadKeys;

fn key_state(shift: bool, altgr: bool) -> [u8; 256] {
    let mut ks = [0u8; 256];
    if shift {
        ks[VK_SHIFT.0 as usize] = 0x80;
        ks[VK_LSHIFT.0 as usize] = 0x80;
    }
    if altgr {
        ks[VK_CONTROL.0 as usize] = 0x80;
        ks[VK_LCONTROL.0 as usize] = 0x80;
        ks[VK_MENU.0 as usize] = 0x80;
        ks[VK_RMENU.0 as usize] = 0x80;
    }
    ks
}

pub fn scan_of(vk: u16, hkl: isize) -> u32 {
    unsafe { MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC_EX, Some(HKL(hkl as *mut _))) }
}

fn to_unicode(vk: u16, hkl: isize, shift: bool, altgr: bool, flags: u32) -> (i32, [u16; 4]) {
    let ks = key_state(shift, altgr);
    let mut buf = [0u16; 4];
    let scan = scan_of(vk, hkl) & 0xFF;
    let r = unsafe { ToUnicodeEx(vk as u32, scan, &ks, &mut buf, flags, Some(HKL(hkl as *mut _))) };
    (r, buf)
}

/// Flush the calling thread's dead-key state (flag 0 with Space until it is quiet).
fn flush(hkl: isize) {
    for _ in 0..3 {
        let (r, _) = to_unicode(VK_SPACE.0, hkl, false, false, 0);
        if r >= 0 {
            break;
        }
    }
}

/// Learn the layout on the calling thread (a worker: flag 0 is state-changing).
pub fn learn(hkl: isize) -> DeadKeys {
    let mut table = DeadKeys::default();
    let states = [(false, false), (true, false), (false, true), (true, true)];
    let mut dead: Vec<((u16, bool, bool), char)> = vec![];
    let mut plain: Vec<((u16, bool, bool), char)> = vec![];
    for vk in 1u16..=0xFE {
        if matches!(VIRTUAL_KEY(vk), VK_PACKET | VK_PROCESSKEY | VK_SHIFT | VK_CONTROL | VK_MENU | VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN | VK_CAPITAL | VK_NUMLOCK | VK_SCROLL) {
            continue;
        }
        if scan_of(vk, hkl) == 0 {
            continue;
        }
        for (shift, altgr) in states {
            let (r, buf) = to_unicode(vk, hkl, shift, altgr, 0x4);
            let kp = (vk, shift, altgr);
            if r < 0 {
                if let Some(c) = char::from_u32(buf[0] as u32) {
                    dead.push((kp, c));
                    table.dead.insert(c);
                }
            } else if r == 1
                && let Some(c) = char::from_u32(buf[0] as u32)
                && c >= ' '
            {
                plain.push((kp, c));
            }
        }
    }
    // compositions: dead then each plain key
    flush(hkl);
    for (dk, dch) in &dead {
        for (kp, c) in &plain {
            flush(hkl);
            let (r0, _) = to_unicode(dk.0, hkl, dk.1, dk.2, 0);
            if r0 >= 0 {
                continue;
            }
            let (r, buf) = to_unicode(kp.0, hkl, kp.1, kp.2, 0);
            if r == 1
                && let Some(x) = char::from_u32(buf[0] as u32)
                && x != *c
            {
                table.add(*dch, *c, x);
            }
        }
    }
    flush(hkl);
    table
}

/// The engine's keyboard model for an HKL: AZERTY for French (France / Belgium) layouts,
/// US-International when `'` is a dead key, else plain US (QWERTY geometry).
pub fn engine_layout(hkl: isize, table: &DeadKeys) -> engine::Layout {
    let lang = (hkl as u64 & 0xFFFF) as u16;
    let layout_id = ((hkl as u64 >> 16) & 0xFFFF) as u16;
    if matches!(lang, 0x040C | 0x080C) || matches!(layout_id, 0x040C | 0x080C) {
        return engine::Layout::Azerty;
    }
    if table.dead.contains(&'\'') { engine::Layout::UsIntl } else { engine::Layout::Us }
}

pub fn hkl_name(hkl: isize) -> String {
    format!("{:#010x}", hkl as u64 & 0xFFFF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_layout_follows_the_language_and_the_dead_apostrophe() {
        let mut intl = DeadKeys::default();
        intl.dead.insert('\'');
        assert_eq!(engine_layout(0xF001_0409u32 as i32 as isize, &intl), engine::Layout::UsIntl);
        assert_eq!(engine_layout(0x0409_0409, &DeadKeys::default()), engine::Layout::Us);
        assert_eq!(engine_layout(0x040C_040C, &DeadKeys::default()), engine::Layout::Azerty);
        assert_eq!(engine_layout(0x1009_1009, &DeadKeys::default()), engine::Layout::Us, "Canadian French is QWERTY");
        assert_eq!(hkl_name(0x0409_0409), "0x04090409");
    }

    /// Learning uses `ToUnicodeEx` flag 0 on this thread's private state: no window, no
    /// input, no hook. It only reads the installed layouts.
    #[test]
    fn learning_the_current_layout_finds_its_dead_keys() {
        let hkl = unsafe { GetKeyboardLayout(0).0 as isize };
        let t = learn(hkl);
        // (US-International has five dead keys; plain US has none: either answer is fine)
        assert!(t.dead.len() <= 8, "{:?}", t.dead);
        if t.dead.contains(&'\'') {
            assert_eq!(t.compose.get(&('\'', 'e')), Some(&'é'));
            assert_eq!(t.compose.get(&('\'', 'c')), Some(&'ç'), "the layout's own table, not NFC");
        }
    }
}
