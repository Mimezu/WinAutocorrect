//! Layout knowledge: dead keys and their compositions, learned from the layout itself with
//! `ToUnicodeEx` (flag 0, on a worker thread, never in the hook), plus the composer the engine
//! runs on the hook's flag-0x4 output. Also the reverse map (char → keys) for scan-code typing.

use std::collections::HashMap;

use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// A physical key with a shift state, as `VkKeyScanEx` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyPress {
    pub vk: u16,
    pub shift: bool,
    pub altgr: bool,
}

#[derive(Clone, Debug)]
pub struct DeadKey {
    pub key: KeyPress,
    /// The spacing character the dead key stands for (`'`, `^`, `¨` …).
    pub ch: char,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub hkl: isize,
    pub name: String,
    pub dead: Vec<DeadKey>,
    /// (dead spacing char, base char) → composed char, straight from the layout.
    pub compose: HashMap<(char, char), char>,
    /// What the layout does with (dead, dead): ret value and chars, for the report.
    pub dead_dead: Vec<(char, char, i32, String)>,
    /// char → key, for every plain/shift/AltGr/AltGr+Shift key.
    pub chars: HashMap<char, KeyPress>,
}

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

pub fn hkl_name(hkl: isize) -> String {
    // KLID of the *active* layout only; for a report, the HKL itself is good enough.
    format!("{:#010x}", hkl as u64 & 0xFFFF_FFFF)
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

impl Layout {
    /// Learn the layout on the calling thread. Uses flag 0 (state-changing) on purpose; call it
    /// from a worker thread, never from the hook.
    pub fn learn(hkl: isize) -> Layout {
        let mut lay = Layout { hkl, name: hkl_name(hkl), ..Default::default() };
        let states = [(false, false), (true, false), (false, true), (true, true)];
        let mut plain: Vec<(KeyPress, char)> = vec![];
        for vk in 1u16..=0xFE {
            if matches!(VIRTUAL_KEY(vk), VK_PACKET | VK_PROCESSKEY | VK_SHIFT | VK_CONTROL | VK_MENU | VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN | VK_CAPITAL | VK_NUMLOCK | VK_SCROLL) {
                continue;
            }
            if scan_of(vk, hkl) == 0 {
                continue;
            }
            for (shift, altgr) in states {
                let (r, buf) = to_unicode(vk, hkl, shift, altgr, 0x4);
                let kp = KeyPress { vk, shift, altgr };
                if r < 0 {
                    if let Some(c) = char::from_u32(buf[0] as u32) {
                        lay.dead.push(DeadKey { key: kp, ch: c });
                    }
                } else if r == 1 {
                    if let Some(c) = char::from_u32(buf[0] as u32) {
                        if c >= ' ' {
                            // prefer the simplest way to type a char
                            lay.chars.entry(c).or_insert(kp);
                            plain.push((kp, c));
                        }
                    }
                }
            }
        }
        // compositions: dead then each plain key
        flush(hkl);
        let deads = lay.dead.clone();
        for d in &deads {
            for (kp, c) in &plain {
                flush(hkl);
                let (r0, _) = to_unicode(d.key.vk, hkl, d.key.shift, d.key.altgr, 0);
                if r0 >= 0 {
                    continue; // not dead with flag 0?! record nothing
                }
                let (r, buf) = to_unicode(kp.vk, hkl, kp.shift, kp.altgr, 0);
                if r == 1 {
                    if let Some(x) = char::from_u32(buf[0] as u32) {
                        if x != *c {
                            lay.compose.insert((d.ch, *c), x);
                        }
                    }
                }
            }
            for d2 in &deads {
                flush(hkl);
                let _ = to_unicode(d.key.vk, hkl, d.key.shift, d.key.altgr, 0);
                let (r, buf) = to_unicode(d2.key.vk, hkl, d2.key.shift, d2.key.altgr, 0);
                let s: String = buf.iter().take(r.unsigned_abs() as usize).filter_map(|&u| char::from_u32(u as u32)).collect();
                lay.dead_dead.push((d.ch, d2.ch, r, s));
            }
        }
        flush(hkl);
        lay
    }

    pub fn is_dead(&self, kp: KeyPress) -> Option<char> {
        self.dead.iter().find(|d| d.key == kp).map(|d| d.ch)
    }

    /// Keys to type `c` on this layout: one key, or dead key + base, or dead key + Space for the
    /// spacing accent itself. None if the layout cannot type it.
    pub fn keys_for(&self, c: char) -> Option<Vec<KeyPress>> {
        if let Some(&kp) = self.chars.get(&c) {
            return Some(vec![kp]);
        }
        // the spacing form of a dead key: dead + space
        if let Some(d) = self.dead.iter().find(|d| d.ch == c) {
            return Some(vec![d.key, KeyPress { vk: VK_SPACE.0, shift: false, altgr: false }]);
        }
        // composed: find (dead, base) → c
        for ((dch, base), out) in &self.compose {
            if *out == c {
                let d = self.dead.iter().find(|d| d.ch == *dch)?;
                let b = self.chars.get(base)?;
                return Some(vec![d.key, *b]);
            }
        }
        None
    }

    /// The research note's rule: spacing accent → combining mark, then canonical composition.
    /// Hand table limited to the letters in the matrix; used only to compare with the layout's table.
    pub fn nfc_rule(dead: char, base: char) -> Option<char> {
        let acc = match dead {
            '\'' | '´' => 0,
            '`' => 1,
            '^' => 2,
            '"' | '¨' => 3,
            '~' => 4,
            ',' | '¸' => 5,
            _ => return None,
        };
        // rows: acute grave circ diaer tilde cedilla
        let table: &[(char, [Option<char>; 6])] = &[
            ('a', [Some('á'), Some('à'), Some('â'), Some('ä'), Some('ã'), None]),
            ('e', [Some('é'), Some('è'), Some('ê'), Some('ë'), Some('ẽ'), None]),
            ('i', [Some('í'), Some('ì'), Some('î'), Some('ï'), Some('ĩ'), None]),
            ('o', [Some('ó'), Some('ò'), Some('ô'), Some('ö'), Some('õ'), None]),
            ('u', [Some('ú'), Some('ù'), Some('û'), Some('ü'), Some('ũ'), None]),
            ('y', [Some('ý'), None, Some('ŷ'), Some('ÿ'), Some('ỹ'), None]),
            ('c', [Some('ć'), None, Some('ĉ'), None, None, Some('ç')]),
            ('n', [Some('ń'), None, None, None, Some('ñ'), None]),
            ('A', [Some('Á'), Some('À'), Some('Â'), Some('Ä'), Some('Ã'), None]),
            ('E', [Some('É'), Some('È'), Some('Ê'), Some('Ë'), Some('Ẽ'), None]),
            ('I', [Some('Í'), Some('Ì'), Some('Î'), Some('Ï'), Some('Ĩ'), None]),
            ('O', [Some('Ó'), Some('Ò'), Some('Ô'), Some('Ö'), Some('Õ'), None]),
            ('U', [Some('Ú'), Some('Ù'), Some('Û'), Some('Ü'), Some('Ũ'), None]),
            ('Y', [Some('Ý'), None, Some('Ŷ'), Some('Ÿ'), Some('Ỹ'), None]),
            ('C', [Some('Ć'), None, Some('Ĉ'), None, None, Some('Ç')]),
            ('N', [Some('Ń'), None, None, None, Some('Ñ'), None]),
        ];
        table.iter().find(|(b, _)| *b == base).and_then(|(_, row)| row[acc])
    }
}

/// The engine's dead-key composer over flag-0x4 decoder output.
#[derive(Default)]
pub struct Composer {
    pub pending: Option<char>,
}

impl Composer {
    /// Feed one decoded key-down. `ret`/`chars` straight from ToUnicodeEx. Returns the text the
    /// app will show for this key.
    ///
    /// Measured 2026-12-03: the kernel's dead-key state is shared, and flag 0x4 only stops
    /// `ToUnicodeEx` from *changing* it; it still *reads* it. So when the app has already
    /// processed the dead key (normal typing speed), the hook's call returns the final result
    /// (composed char, or both chars as ret 2). When the app has not yet processed it (a fast
    /// burst, a slow app), the hook sees the plain key and we compose from the layout's table.
    pub fn feed(&mut self, lay: &Layout, ret: i32, chars: &[u16; 4], vk: u32) -> String {
        let mut out = String::new();
        if ret < 0 {
            let d = char::from_u32(chars[0] as u32).unwrap_or('?');
            if let Some(p) = self.pending.take() {
                // dead key after a pending dead key: Windows emits both and clears (measured;
                // no layout here chains dead keys)
                out.push(p);
                out.push(d);
                return out;
            }
            self.pending = Some(d);
            return out;
        }
        if ret == 0 {
            // no character (modifier, navigation…). Windows keeps the dead key pending for
            // modifiers; other keys we do not model here.
            return out;
        }
        let s: String = chars.iter().take(ret as usize).filter_map(|&u| char::from_u32(u as u32)).collect();
        let Some(p) = self.pending.take() else {
            out.push_str(&s);
            return out;
        };
        if ret >= 2 {
            // the kernel already resolved "pending + key" as two chars (non-composing pair)
            out.push_str(&s);
            return out;
        }
        let first = s.chars().next().unwrap_or(' ');
        if first == ' ' && vk == VK_SPACE.0 as u32 {
            out.push(p); // dead + Space = the spacing accent
        } else if first == p || lay.compose.iter().any(|((d, _), x)| *d == p && *x == first) {
            out.push(first); // the kernel composed it for us (app processed the dead key first)
        } else if let Some(&x) = lay.compose.get(&(p, first)) {
            out.push(x); // app has not processed the dead key yet: compose from the layout table
        } else {
            out.push(p);
            out.push(first);
        }
        out
    }
    pub fn reset(&mut self) {
        self.pending = None;
    }
}
