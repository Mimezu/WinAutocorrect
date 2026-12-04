//! The dead-key composer over the hook's flag-0x4 decoder output (M0-keys §2.1). The kernel's
//! dead-key state is shared with the app and flag 0x4 only stops `ToUnicodeEx` from writing
//! it, so the hook sometimes sees the already-composed letter and sometimes the plain base
//! key (a burst, a slow app). The composer accepts both, using the layout's own table (learned
//! with flag 0 on a worker thread, never NFC: `'` + c is ç on US-International).
//! Rules: dead + dead = both characters, no chaining; dead + Space = the spacing accent.
//! Pure parts (tested): the composer over a hand-made table in both orders.
//! Doc: docs/APP.md.

use std::collections::{HashMap, HashSet};

/// What a layout does with its dead keys.
#[derive(Clone, Debug, Default)]
pub struct DeadKeys {
    /// (dead spacing char, base char) -> composed char, straight from the layout.
    pub compose: HashMap<(char, char), char>,
    /// Every composed output, for recognising a kernel-composed result.
    pub outputs: HashSet<char>,
    /// The spacing characters of the dead keys.
    pub dead: HashSet<char>,
}

impl DeadKeys {
    pub fn add(&mut self, dead: char, base: char, out: char) {
        self.dead.insert(dead);
        self.outputs.insert(out);
        self.compose.insert((dead, base), out);
    }

    /// A small US-International table (the letters of the M0 matrix), for tests and as the
    /// fallback until the real one is learned.
    pub fn us_international() -> DeadKeys {
        let mut d = DeadKeys::default();
        let rows: [(char, &[(char, char)]); 5] = [
            ('\'', &[('a', 'á'), ('e', 'é'), ('i', 'í'), ('o', 'ó'), ('u', 'ú'), ('y', 'ý'), ('c', 'ç'), ('A', 'Á'), ('E', 'É'), ('I', 'Í'), ('O', 'Ó'), ('U', 'Ú'), ('Y', 'Ý'), ('C', 'Ç')]),
            ('"', &[('a', 'ä'), ('e', 'ë'), ('i', 'ï'), ('o', 'ö'), ('u', 'ü'), ('y', 'ÿ'), ('A', 'Ä'), ('E', 'Ë'), ('I', 'Ï'), ('O', 'Ö'), ('U', 'Ü')]),
            ('`', &[('a', 'à'), ('e', 'è'), ('i', 'ì'), ('o', 'ò'), ('u', 'ù'), ('A', 'À'), ('E', 'È'), ('I', 'Ì'), ('O', 'Ò'), ('U', 'Ù')]),
            ('^', &[('a', 'â'), ('e', 'ê'), ('i', 'î'), ('o', 'ô'), ('u', 'û'), ('A', 'Â'), ('E', 'Ê'), ('I', 'Î'), ('O', 'Ô'), ('U', 'Û')]),
            ('~', &[('a', 'ã'), ('o', 'õ'), ('n', 'ñ'), ('A', 'Ã'), ('O', 'Õ'), ('N', 'Ñ')]),
        ];
        for (dead, pairs) in rows {
            d.dead.insert(dead);
            for (base, out) in pairs {
                d.add(dead, *base, *out);
            }
        }
        d
    }
}

/// The composer: one per field, reset with the word model.
#[derive(Default, Debug)]
pub struct Composer {
    pub pending: Option<char>,
    /// The kernel said something the model cannot follow (a late flush, no character for a
    /// key while a dead key was pending): the word model must reset, no correction (M0-keys,
    /// separate-process run: `~`+t decoded as nothing, then `~t~s` one key late).
    pub desynced: bool,
}

impl Composer {
    /// Feed one decoded key-down: `ret` and `chars` straight from `ToUnicodeEx`, `space` when
    /// the key is the Space bar. Returns the text the app will show for this key.
    pub fn feed(&mut self, table: &DeadKeys, ret: i32, chars: &[u16; 4], space: bool) -> String {
        let mut out = String::new();
        if ret < 0 {
            let d = char::from_u32(chars[0] as u32).unwrap_or('?');
            if let Some(p) = self.pending.take() {
                // dead key after a pending dead key: Windows emits both and clears (measured)
                out.push(p);
                out.push(d);
                return out;
            }
            self.pending = Some(d);
            return out;
        }
        if ret == 0 {
            // no character for this key: Windows keeps a pending dead key only for modifiers,
            // and the hook never sends those here, so the state is unknown now
            if self.pending.take().is_some() {
                self.desynced = true;
            }
            return out;
        }
        let s: String = char::decode_utf16(chars.iter().copied().take(ret as usize)).map(|r| r.unwrap_or('\u{FFFD}')).collect();
        let Some(p) = self.pending.take() else {
            if ret >= 2 {
                // several characters with nothing pending: a late flush of an earlier pair
                self.desynced = true;
            }
            out.push_str(&s);
            return out;
        };
        if ret >= 2 {
            // the kernel already resolved "pending + key" as two chars (a non-composing pair);
            // anything else (a longer flush) is out of step with the app
            if !(s.chars().count() == 2 && s.starts_with(p)) {
                self.desynced = true;
            }
            out.push_str(&s);
            return out;
        }
        let first = s.chars().next().unwrap_or(' ');
        if first == ' ' && space {
            out.push(p); // dead + Space = the spacing accent
        } else if first == p || table.outputs.contains(&first) || (!first.is_ascii() && first.is_alphabetic()) {
            // the kernel composed it for us (the app processed the dead key first); an accented
            // letter we have no table for is composed too (the table is still being learned)
            out.push(first);
        } else if let Some(&x) = table.compose.get(&(p, first)) {
            out.push(x); // the app has not processed the dead key yet: compose from the table
        } else {
            out.push(p);
            out.push(first);
        }
        out
    }

    pub fn reset(&mut self) {
        self.pending = None;
        self.desynced = false;
    }

    /// True once if the model may be out of step with the app since the last call.
    pub fn take_desynced(&mut self) -> bool {
        std::mem::take(&mut self.desynced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> [u16; 4] {
        let mut b = [0u16; 4];
        for (i, x) in s.encode_utf16().take(4).enumerate() {
            b[i] = x;
        }
        b
    }

    #[test]
    fn the_kernel_composed_result_is_taken_as_is() {
        let t = DeadKeys::us_international();
        let mut c = Composer::default();
        assert_eq!(c.feed(&t, -1, &u("'"), false), "");
        assert_eq!(c.feed(&t, 1, &u("é"), false), "é", "the app processed the dead key first");
        assert_eq!(c.pending, None);
    }

    #[test]
    fn a_burst_is_composed_from_the_layout_table() {
        let t = DeadKeys::us_international();
        let mut c = Composer::default();
        assert_eq!(c.feed(&t, -1, &u("'"), false), "");
        assert_eq!(c.feed(&t, 1, &u("c"), false), "ç", "the layout's table, not NFC (ć)");
        assert_eq!(c.feed(&t, -1, &u("^"), false), "");
        assert_eq!(c.feed(&t, 1, &u("E"), false), "Ê");
    }

    #[test]
    fn dead_plus_space_dead_plus_dead_and_non_composing_pairs() {
        let t = DeadKeys::us_international();
        let mut c = Composer::default();
        assert_eq!(c.feed(&t, -1, &u("'"), false), "");
        assert_eq!(c.feed(&t, 1, &u(" "), true), "'", "don't: dead + Space is the apostrophe");
        assert_eq!(c.feed(&t, -1, &u("'"), false), "");
        assert_eq!(c.feed(&t, -1, &u("^"), false), "'^", "both characters, no chaining");
        assert_eq!(c.pending, None);
        assert_eq!(c.feed(&t, -1, &u("'"), false), "");
        assert_eq!(c.feed(&t, 2, &u("'t"), false), "'t", "the kernel said: two characters");
        assert_eq!(c.feed(&t, -1, &u("~"), false), "");
        assert_eq!(c.feed(&t, 1, &u("t"), false), "~t", "no composition in the table: both chars");
    }

    #[test]
    fn composition_and_reset() {
        let t = DeadKeys::us_international();
        let mut c = Composer::default();
        // (the hook never sends modifier keys to the composer; Windows keeps the dead key
        // pending through them, and so does the composer by not being called at all)
        assert_eq!(c.feed(&t, -1, &u("`"), false), "");
        assert_eq!(c.feed(&t, 1, &u("a"), false), "à");
        c.feed(&t, -1, &u("`"), false);
        c.reset();
        assert_eq!(c.feed(&t, 1, &u("a"), false), "a");
    }

    /// M0-keys, separate-process run: `~` then t. Whatever the kernel does with its own
    /// state, the plain base key coming back resolves the pair now, not one key later.
    #[test]
    fn a_dead_key_and_a_non_composing_letter_resolve_at_once() {
        let t = DeadKeys::us_international();
        let mut c = Composer::default();
        assert_eq!(c.feed(&t, -1, &u("~"), false), "");
        assert_eq!(c.feed(&t, 1, &u("t"), false), "~t");
        assert_eq!(c.pending, None);
        assert!(!c.take_desynced());
        assert_eq!(c.feed(&t, -1, &u("~"), false), "");
        assert_eq!(c.feed(&t, 1, &u("s"), false), "~s");
        // the kernel's own two-character answer is the same thing
        c.feed(&t, -1, &u("~"), false);
        assert_eq!(c.feed(&t, 2, &u("~t"), false), "~t");
        assert!(!c.take_desynced());
    }

    #[test]
    fn a_late_flush_or_a_silent_key_marks_the_model_out_of_step() {
        let t = DeadKeys::us_international();
        let mut c = Composer::default();
        // the kernel flushed an earlier pair together with this one
        c.feed(&t, -1, &u("~"), false);
        assert_eq!(c.feed(&t, 4, &u("~t~s"), false), "~t~s");
        assert!(c.take_desynced(), "longer than pending + one key");
        assert!(!c.take_desynced(), "reported once");
        // a key that gave no character while a dead key was pending
        c.feed(&t, -1, &u("'"), false);
        assert_eq!(c.feed(&t, 0, &u(""), false), "");
        assert!(c.take_desynced());
        assert_eq!(c.pending, None, "the pending key is dropped, not kept for one key later");
        // two characters with nothing pending
        assert_eq!(c.feed(&t, 2, &u("'t"), false), "'t");
        assert!(c.take_desynced());
        c.feed(&t, -1, &u("'"), false);
        c.reset();
        assert!(!c.desynced && c.pending.is_none());
    }

    #[test]
    fn an_accented_letter_outside_the_table_counts_as_composed() {
        let t = DeadKeys::default();
        let mut c = Composer::default();
        c.feed(&t, -1, &u("'"), false);
        assert_eq!(c.feed(&t, 1, &u("é"), false), "é", "the table is still being learned");
    }
}
