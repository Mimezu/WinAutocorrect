//! The keyboard as geometry: where each key sits on US QWERTY (US and US-International share
//! it) and French AZERTY, and what a typing slip between two keys costs. Neighbouring keys are
//! cheap, a transposition is cheap, a far key is expensive, and an edit on the first letter costs
//! extra (people rarely miss it, and names differ from words there). The layout is a parameter.
//! Pure parts (tested): adjacency, shift pairs, the weighted alignment. Doc: docs/ENGINE.md §3.

use crate::params::Params;
use crate::token::{MAX_WORD, lower, strip_accent};
#[cfg(test)]
use crate::token::same_base;

/// The physical layout the user types on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Layout {
    /// US QWERTY
    Us,
    /// US-International (same geometry as US; accents come from dead keys)
    #[default]
    UsIntl,
    /// French AZERTY
    Azerty,
}

impl Layout {
    pub fn parse(s: &str) -> Option<Layout> {
        match s.to_ascii_lowercase().as_str() {
            "us" | "qwerty" => Some(Layout::Us),
            "us-intl" | "usintl" | "us-international" => Some(Layout::UsIntl),
            "azerty" | "fr" => Some(Layout::Azerty),
            _ => None,
        }
    }
}

/// Number of key codes a layout table holds.
const KEYS: usize = 64;
/// Code for a character that is on no key.
const NO_KEY: u8 = 255;

/// Which code a character maps to (letters, digits, common punctuation, French accented keys).
fn key_code(ch: char) -> u8 {
    let c = lower(ch);
    match c {
        'a'..='z' => c as u8 - b'a',
        '0'..='9' => 26 + (c as u8 - b'0'),
        ';' => 36,
        '\'' => 37,
        ',' => 38,
        '.' => 39,
        '/' => 40,
        '[' => 41,
        ']' => 42,
        '-' => 43,
        '=' => 44,
        '`' => 45,
        '\\' => 46,
        'é' => 47,
        'è' => 48,
        'ç' => 49,
        'à' => 50,
        'ù' => 51,
        '²' => 52,
        '^' => 53,
        '$' => 54,
        '*' => 55,
        '!' => 56,
        '<' => 57,
        ':' => 58,
        '"' => 59,
        '(' => 60,
        ')' => 61,
        '_' => 62,
        '&' => 63,
        _ => NO_KEY,
    }
}

/// Key positions for one layout: (x, y) per code, in key widths; `None` when the key is absent.
fn positions(layout: Layout) -> [Option<(f32, f32)>; KEYS] {
    let mut pos = [None; KEYS];
    let mut row = |y: f32, x0: f32, keys: &str| {
        for (i, ch) in keys.chars().enumerate() {
            let code = key_code(ch);
            if code != NO_KEY {
                pos[code as usize] = Some((x0 + i as f32, y));
            }
        }
    };
    match layout {
        Layout::Us | Layout::UsIntl => {
            row(0.0, 0.0, "`1234567890-=");
            row(1.0, 1.5, "qwertyuiop[]\\");
            row(2.0, 1.75, "asdfghjkl;'");
            row(3.0, 2.25, "zxcvbnm,./");
        }
        Layout::Azerty => {
            row(0.0, 0.0, "²&é\"'(-è_çà)=");
            row(1.0, 1.5, "azertyuiop^$");
            row(2.0, 1.75, "qsdfghjklmù*");
            row(3.0, 1.25, "<wxcvbn,;:!");
        }
    }
    pos
}

/// Keys that share a physical key with Shift: the typed one for the intended one.
/// On AZERTY the digits sit on Shift of the accented letters; on US, digits and symbols pair.
#[cfg(test)]
fn shift_pair(layout: Layout, a: char, b: char) -> bool {
    let (a, b) = (lower(a), lower(b));
    shift_pairs(layout).iter().any(|&(x, y)| (x == a && y == b) || (x == b && y == a))
}

/// The pairs `shift_pair` checks.
fn shift_pairs(layout: Layout) -> &'static [(char, char)] {
    match layout {
        Layout::Azerty => &[
            ('&', '1'),
            ('é', '2'),
            ('"', '3'),
            ('\'', '4'),
            ('(', '5'),
            ('-', '6'),
            ('è', '7'),
            ('_', '8'),
            ('ç', '9'),
            ('à', '0'),
            (',', '?'),
            (';', '.'),
            (':', '/'),
            ('!', '§'),
            ('ù', '%'),
            ('*', 'µ'),
            ('^', '¨'),
            ('$', '£'),
        ],
        Layout::Us | Layout::UsIntl => &[
            ('1', '!'),
            ('2', '@'),
            ('3', '#'),
            ('4', '$'),
            ('5', '%'),
            ('6', '^'),
            ('7', '&'),
            ('8', '*'),
            ('9', '('),
            ('0', ')'),
            ('-', '_'),
            ('=', '+'),
            (';', ':'),
            ('\'', '"'),
            (',', '<'),
            ('.', '>'),
            ('/', '?'),
            ('`', '~'),
        ],
    }
}

/// How two keys relate on the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    Same,
    /// side by side on the same row
    Adjacent,
    /// one row apart, nearly above/below
    Diagonal,
    /// same row, further away
    SameRow,
    Far,
}

/// Edit costs for one layout, precomputed per key-code pair.
pub struct KeyboardModel {
    layout: Layout,
    sub: [[f32; KEYS]; KEYS],
    relation: [[Relation; KEYS]; KEYS],
    cost_insert: f32,
    cost_insert_adjacent: f32,
    cost_insert_double: f32,
    cost_delete: f32,
    cost_delete_apostrophe: f32,
    cost_transpose: f32,
    cost_sub_accent: f32,
    cost_sub_shift_pair: f32,
    cost_sub_far: f32,
    cost_first_letter: f32,
    cost_last_letter: f32,
}

/// What the alignment found, besides its cost.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Alignment {
    /// Total edit cost (natural-log units).
    pub cost: f32,
    /// Any edit on the first letter.
    pub first_letter: bool,
    /// Any substitution between far keys.
    pub far_key: bool,
    /// Every edit was an accent difference (ecole -> école).
    pub accents_only: bool,
}

const F_FIRST: u8 = 1;
const F_FAR: u8 = 2;
const F_NON_ACCENT: u8 = 4;

/// One character as `align` needs it: lowercase, without accent, key code, and whether it is
/// in a shift pair of the layout.
#[derive(Clone, Copy, Default)]
struct CharInfo {
    l: char,
    s: char,
    k: u8,
    pair: bool,
}

impl KeyboardModel {
    pub fn new(layout: Layout, p: &Params) -> KeyboardModel {
        let pos = positions(layout);
        let mut sub = [[p.cost_sub_far; KEYS]; KEYS];
        let mut relation = [[Relation::Far; KEYS]; KEYS];
        for a in 0..KEYS {
            for b in 0..KEYS {
                let r = match (pos[a], pos[b]) {
                    _ if a == b => Relation::Same,
                    (Some((ax, ay)), Some((bx, by))) => {
                        let dx = (ax - bx).abs();
                        let dy = (ay - by).abs();
                        if dy < 0.5 && dx <= 1.05 {
                            Relation::Adjacent
                        } else if (dy - 1.0).abs() < 0.5 && dx <= 1.3 {
                            Relation::Diagonal
                        } else if dy < 0.5 {
                            Relation::SameRow
                        } else {
                            Relation::Far
                        }
                    }
                    _ => Relation::Far,
                };
                relation[a][b] = r;
                sub[a][b] = match r {
                    Relation::Same => 0.0,
                    Relation::Adjacent => p.cost_sub_adjacent,
                    Relation::Diagonal => p.cost_sub_diagonal,
                    Relation::SameRow => p.cost_sub_same_row,
                    Relation::Far => p.cost_sub_far,
                };
            }
        }
        KeyboardModel {
            layout,
            sub,
            relation,
            cost_insert: p.cost_insert,
            cost_insert_adjacent: p.cost_insert_adjacent,
            cost_insert_double: p.cost_insert_double,
            cost_delete: p.cost_delete,
            cost_delete_apostrophe: p.cost_delete_apostrophe,
            cost_transpose: p.cost_transpose,
            cost_sub_accent: p.cost_sub_accent,
            cost_sub_shift_pair: p.cost_sub_shift_pair,
            cost_sub_far: p.cost_sub_far,
            cost_first_letter: p.cost_first_letter,
            cost_last_letter: p.cost_last_letter,
        }
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Relation of two characters on this layout.
    pub fn relation(&self, a: char, b: char) -> Relation {
        let (ca, cb) = (key_code(a), key_code(b));
        if lower(a) == lower(b) {
            return Relation::Same;
        }
        if ca == NO_KEY || cb == NO_KEY {
            return Relation::Far;
        }
        self.relation[ca as usize][cb as usize]
    }

    /// Cost of typing `typed` when `intended` was meant (one character).
    #[cfg(test)]
    fn sub_cost(&self, intended: char, typed: char) -> (f32, u8) {
        if intended == typed {
            return (0.0, 0);
        }
        if lower(intended) == lower(typed) {
            // (a case difference is not a typing slip here: casing is decided elsewhere)
            return (0.0, 0);
        }
        if same_base(intended, typed) {
            return (self.cost_sub_accent, 0);
        }
        if shift_pair(self.layout, intended, typed) {
            return (self.cost_sub_shift_pair, F_NON_ACCENT);
        }
        let (ci, ct) = (key_code(intended), key_code(typed));
        if ci == NO_KEY || ct == NO_KEY {
            return (self.cost_sub_far, F_FAR | F_NON_ACCENT);
        }
        let c = self.sub[ci as usize][ct as usize];
        let far = if self.relation[ci as usize][ct as usize] == Relation::Far { F_FAR } else { 0 };
        (c, far | F_NON_ACCENT)
    }

    /// Cost of an extra typed character `ch` whose neighbours in the typed word are `prev` / `next`.
    fn insert_cost(&self, ch: char, prev: Option<char>, next: Option<char>) -> f32 {
        if let Some(p) = prev
            && lower(p) == lower(ch)
        {
            return self.cost_insert_double;
        }
        if let Some(n) = next
            && lower(n) == lower(ch)
        {
            return self.cost_insert_double;
        }
        let near = |o: Option<char>| {
            o.is_some_and(|c| matches!(self.relation(c, ch), Relation::Adjacent | Relation::Diagonal))
        };
        if near(prev) || near(next) { self.cost_insert_adjacent } else { self.cost_insert }
    }

    /// Weighted alignment: the cost of having typed `typed` while meaning `intended`
    /// (both lowercase or not; case differences are free). Transpositions count once.
    ///
    /// (`align_reference` is the plain form: this one looks each character up once per word,
    /// not once per cell, and does every sum in the same order, so the costs are identical)
    pub fn align(&self, intended: &[char], typed: &[char]) -> Alignment {
        let (n, m) = (intended.len(), typed.len());
        if n > MAX_WORD || m > MAX_WORD {
            return Alignment {
                cost: self.cost_sub_far * n.abs_diff(m).max(1) as f32,
                first_letter: false,
                far_key: true,
                accents_only: false,
            };
        }
        let pairs = shift_pairs(self.layout);
        let info = |c: char| {
            let l = lower(c);
            CharInfo { l, s: strip_accent(l), k: key_code(c), pair: pairs.iter().any(|&(x, y)| x == l || y == l) }
        };
        let mut ti = [CharInfo::default(); MAX_WORD];
        let mut ins = [0.0f32; MAX_WORD + 1];
        for j in 0..m {
            ti[j] = info(typed[j]);
        }
        for j in 1..=m {
            let prev = if j >= 2 { Some(typed[j - 2]) } else { None };
            let next = typed.get(j).copied();
            ins[j] = self.insert_cost(typed[j - 1], prev, next);
        }
        let mut ii = [CharInfo::default(); MAX_WORD];
        for i in 0..n {
            ii[i] = info(intended[i]);
        }
        // (sub_cost on the looked-up characters: the same answer in the same order)
        let sub = |a: &CharInfo, b: &CharInfo| -> (f32, u8) {
            if a.l == b.l {
                return (0.0, 0);
            }
            if a.s == b.s {
                return (self.cost_sub_accent, 0);
            }
            if a.pair && b.pair && pairs.iter().any(|&(x, y)| (x == a.l && y == b.l) || (x == b.l && y == a.l)) {
                return (self.cost_sub_shift_pair, F_NON_ACCENT);
            }
            if a.k == NO_KEY || b.k == NO_KEY {
                return (self.cost_sub_far, F_FAR | F_NON_ACCENT);
            }
            let c = self.sub[a.k as usize][b.k as usize];
            let far = if self.relation[a.k as usize][b.k as usize] == Relation::Far { F_FAR } else { 0 };
            (c, far | F_NON_ACCENT)
        };
        // (cost and flag per cell; three rows kept for the transposition)
        let mut rows = [[(0.0f32, 0u8); MAX_WORD + 1]; 3];
        let first_pen = |i: usize, j: usize| if i <= 1 || j <= 1 { self.cost_first_letter } else { 0.0 };
        let last_pen = |i: usize, j: usize| if (i >= n || j >= m) && !(i <= 1 || j <= 1) { self.cost_last_letter } else { 0.0 };
        let first_flag = |i: usize, j: usize| if i <= 1 || j <= 1 { F_FIRST } else { 0 };

        // row 0: everything in `typed` inserted
        rows[0][0] = (0.0, 0);
        for j in 1..=m {
            let c = ins[j] + first_pen(0, j) + last_pen(0, j);
            rows[0][j] = (rows[0][j - 1].0 + c, rows[0][j - 1].1 | F_NON_ACCENT | first_flag(0, j));
        }
        for i in 1..=n {
            let cur = i % 3;
            let prev = (i + 2) % 3;
            let prev2 = (i + 1) % 3;
            rows[cur][0] = (
                rows[prev][0].0 + self.cost_delete + first_pen(i, 0) + last_pen(i, 0),
                rows[prev][0].1 | F_NON_ACCENT | first_flag(i, 0),
            );
            let a = &ii[i - 1];
            let apostrophe = matches!(intended[i - 1], '\'' | '\u{2019}');
            let del_cost = if i >= 2 && a.l == ii[i - 2].l { self.cost_delete * 0.75 } else { self.cost_delete };
            for j in 1..=m {
                // substitution or match
                let (sc, sf) = sub(a, &ti[j - 1]);
                // (an accent difference is not a slip of the finger: no position penalty for it)
                let (sub_pen, sub_flag) = if sc > 0.0 && sf & F_NON_ACCENT != 0 { (first_pen(i, j) + last_pen(i, j), first_flag(i, j)) } else if sc > 0.0 { (0.0, first_flag(i, j)) } else { (0.0, 0) };
                let mut best = (rows[prev][j - 1].0 + sc + sub_pen, rows[prev][j - 1].1 | sf | sub_flag);
                // deletion: the intended char was not typed
                // (an apostrophe left out is the commonest slip of all: no position penalty)
                let d = if apostrophe { rows[prev][j].0 + self.cost_delete_apostrophe } else { rows[prev][j].0 + del_cost + first_pen(i, j) + last_pen(i, j) };
                if d < best.0 {
                    best = (d, rows[prev][j].1 | F_NON_ACCENT | first_flag(i, j));
                }
                // insertion: an extra typed char
                let ins_c = rows[cur][j - 1].0 + ins[j] + first_pen(i, j) + last_pen(i, j);
                if ins_c < best.0 {
                    best = (ins_c, rows[cur][j - 1].1 | F_NON_ACCENT | first_flag(i, j));
                }
                // transposition of two adjacent letters
                if i > 1 && j > 1 && a.l == ti[j - 2].l && ii[i - 2].l == ti[j - 1].l && a.l != ii[i - 2].l {
                    let t = rows[prev2][j - 2].0 + self.cost_transpose + first_pen(i - 1, j - 1) + last_pen(i, j);
                    if t < best.0 {
                        best = (t, rows[prev2][j - 2].1 | F_NON_ACCENT | first_flag(i - 1, j - 1));
                    }
                }
                rows[cur][j] = best;
            }
        }
        let (cost, flags) = rows[n % 3][m];
        Alignment {
            cost,
            first_letter: flags & F_FIRST != 0,
            far_key: flags & F_FAR != 0,
            accents_only: flags & F_NON_ACCENT == 0 && cost > 0.0,
        }
    }

    /// The straightforward alignment `align` must equal bit for bit (tests only).
    #[cfg(test)]
    /// Weighted alignment: the cost of having typed `typed` while meaning `intended`
    /// (both lowercase or not; case differences are free). Transpositions count once.
    fn align_reference(&self, intended: &[char], typed: &[char]) -> Alignment {
        let (n, m) = (intended.len(), typed.len());
        if n > MAX_WORD || m > MAX_WORD {
            return Alignment {
                cost: self.cost_sub_far * n.abs_diff(m).max(1) as f32,
                first_letter: false,
                far_key: true,
                accents_only: false,
            };
        }
        // (cost and flag per cell; three rows kept for the transposition)
        let mut rows = [[(0.0f32, 0u8); MAX_WORD + 1]; 3];
        let first_pen = |i: usize, j: usize| if i <= 1 || j <= 1 { self.cost_first_letter } else { 0.0 };
        let last_pen = |i: usize, j: usize| if (i >= n || j >= m) && !(i <= 1 || j <= 1) { self.cost_last_letter } else { 0.0 };
        let first_flag = |i: usize, j: usize| if i <= 1 || j <= 1 { F_FIRST } else { 0 };

        // row 0: everything in `typed` inserted
        rows[0][0] = (0.0, 0);
        for j in 1..=m {
            let prev = if j >= 2 { Some(typed[j - 2]) } else { None };
            let next = typed.get(j).copied();
            let c = self.insert_cost(typed[j - 1], prev, next) + first_pen(0, j) + last_pen(0, j);
            rows[0][j] = (rows[0][j - 1].0 + c, rows[0][j - 1].1 | F_NON_ACCENT | first_flag(0, j));
        }
        for i in 1..=n {
            let cur = i % 3;
            let prev = (i + 2) % 3;
            let prev2 = (i + 1) % 3;
            rows[cur][0] = (
                rows[prev][0].0 + self.cost_delete + first_pen(i, 0) + last_pen(i, 0),
                rows[prev][0].1 | F_NON_ACCENT | first_flag(i, 0),
            );
            for j in 1..=m {
                // substitution or match
                let (sc, sf) = self.sub_cost(intended[i - 1], typed[j - 1]);
                // (an accent difference is not a slip of the finger: no position penalty for it)
                let (sub_pen, sub_flag) = if sc > 0.0 && sf & F_NON_ACCENT != 0 { (first_pen(i, j) + last_pen(i, j), first_flag(i, j)) } else if sc > 0.0 { (0.0, first_flag(i, j)) } else { (0.0, 0) };
                let mut best = (rows[prev][j - 1].0 + sc + sub_pen, rows[prev][j - 1].1 | sf | sub_flag);
                // deletion: the intended char was not typed
                // (an apostrophe left out is the commonest slip of all: no position penalty)
                let d = if matches!(intended[i - 1], '\'' | '\u{2019}') {
                    rows[prev][j].0 + self.cost_delete_apostrophe
                } else {
                    let del_cost = if i >= 2 && lower(intended[i - 1]) == lower(intended[i - 2]) { self.cost_delete * 0.75 } else { self.cost_delete };
                    rows[prev][j].0 + del_cost + first_pen(i, j) + last_pen(i, j)
                };
                if d < best.0 {
                    best = (d, rows[prev][j].1 | F_NON_ACCENT | first_flag(i, j));
                }
                // insertion: an extra typed char
                let pch = if j >= 2 { Some(typed[j - 2]) } else { None };
                let nch = typed.get(j).copied();
                let ins = rows[cur][j - 1].0 + self.insert_cost(typed[j - 1], pch, nch) + first_pen(i, j) + last_pen(i, j);
                if ins < best.0 {
                    best = (ins, rows[cur][j - 1].1 | F_NON_ACCENT | first_flag(i, j));
                }
                // transposition of two adjacent letters
                if i > 1
                    && j > 1
                    && lower(intended[i - 1]) == lower(typed[j - 2])
                    && lower(intended[i - 2]) == lower(typed[j - 1])
                    && lower(intended[i - 1]) != lower(intended[i - 2])
                {
                    let t = rows[prev2][j - 2].0 + self.cost_transpose + first_pen(i - 1, j - 1) + last_pen(i, j);
                    if t < best.0 {
                        best = (t, rows[prev2][j - 2].1 | F_NON_ACCENT | first_flag(i - 1, j - 1));
                    }
                }
                rows[cur][j] = best;
            }
        }
        let (cost, flags) = rows[n % 3][m];
        Alignment {
            cost,
            first_letter: flags & F_FIRST != 0,
            far_key: flags & F_FAR != 0,
            accents_only: flags & F_NON_ACCENT == 0 && cost > 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    fn model(l: Layout) -> KeyboardModel {
        KeyboardModel::new(l, &Params::default())
    }

    #[test]
    fn the_fast_alignment_is_identical_to_the_plain_one() {
        // (every word pair from a mixed list, both layouts: same cost bits, same flags)
        let words = [
            "hello", "hwllo", "hzllo", "teh", "the", "école", "ecole", "ecolle", "developpement", "développement", "c'est", "cest", "aujourd'hui", "aujourdhui",
            "naïve", "naive", "cœur", "coeur", "1st", "!st", "don't", "dont", "a", "", "mississippi", "missisipi", "recieve", "receive", "œuvre", "quoi", "qoui",
            "HELLO", "Hello", "ça", "ca", "été", "ete", "9am", "(a", "l'école", "l’école", "zzz", "aa", "abcdefghijklmnopqrstuvwxyzabcdef",
        ];
        for layout in [Layout::Us, Layout::UsIntl, Layout::Azerty] {
            let kb = model(layout);
            for a in words {
                for b in words {
                    let (x, y) = (kb.align(&cs(a), &cs(b)), kb.align_reference(&cs(a), &cs(b)));
                    assert_eq!(x.cost.to_bits(), y.cost.to_bits(), "{a} / {b} on {layout:?}");
                    assert_eq!((x.first_letter, x.far_key, x.accents_only), (y.first_letter, y.far_key, y.accents_only), "{a} / {b}");
                }
            }
        }
    }

    #[test]
    fn neighbours_on_qwerty_and_azerty() {
        let us = model(Layout::Us);
        assert_eq!(us.relation('h', 'j'), Relation::Adjacent);
        assert_eq!(us.relation('e', 'w'), Relation::Adjacent);
        assert_eq!(us.relation('e', 'd'), Relation::Diagonal);
        assert_eq!(us.relation('q', 'p'), Relation::SameRow);
        assert_eq!(us.relation('q', 'm'), Relation::Far);
        assert_eq!(us.relation('a', 'A'), Relation::Same);
        let fr = model(Layout::Azerty);
        assert_eq!(fr.relation('q', 's'), Relation::Adjacent);
        assert_eq!(fr.relation('a', 'z'), Relation::Adjacent);
        assert_eq!(fr.relation('m', 'l'), Relation::Adjacent);
        assert_eq!(fr.relation('é', '"'), Relation::Adjacent);
        assert_eq!(fr.relation('w', 'x'), Relation::Adjacent);
    }

    #[test]
    fn adjacent_slips_cost_less_than_far_ones() {
        let us = model(Layout::Us);
        let near = us.align(&cs("hello"), &cs("hwllo")).cost;
        let far = us.align(&cs("hello"), &cs("hzllo")).cost;
        assert!(near < far, "{near} < {far}");
        assert!(us.align(&cs("hello"), &cs("hzllo")).far_key);
        assert!(!us.align(&cs("hello"), &cs("hwllo")).far_key);
    }

    #[test]
    fn a_transposition_is_one_cheap_edit() {
        let us = model(Layout::Us);
        let a = us.align(&cs("the"), &cs("teh"));
        assert!(a.cost < 2.0, "{a:?}");
        let b = us.align(&cs("mosaic"), &cs("mosiac"));
        assert!(b.cost < 2.0, "{b:?}");
        assert!(!b.first_letter);
    }

    #[test]
    fn first_letter_edits_cost_extra_and_are_flagged() {
        let us = model(Layout::Us);
        let first = us.align(&cs("hello"), &cs("jello"));
        let mid = us.align(&cs("hello"), &cs("helko"));
        assert!(first.first_letter);
        assert!(!mid.first_letter);
        assert!(first.cost > mid.cost, "{} > {}", first.cost, mid.cost);
    }

    #[test]
    fn accent_differences_are_cheap_and_flagged() {
        let us = model(Layout::UsIntl);
        let a = us.align(&cs("école"), &cs("ecole"));
        assert!(a.accents_only, "{a:?}");
        assert!(a.cost < 1.0);
        let b = us.align(&cs("déjà"), &cs("deja"));
        assert!(b.accents_only);
        let c = us.align(&cs("école"), &cs("ecoel"));
        assert!(!c.accents_only);
    }

    #[test]
    fn azerty_digit_for_accent_is_a_shift_pair() {
        let fr = model(Layout::Azerty);
        let a = fr.align(&cs("été"), &cs("2t2"));
        let far = fr.align(&cs("été"), &cs("ztz"));
        assert!(a.cost < far.cost, "{a:?} vs {far:?}");
        assert!(shift_pair(Layout::Azerty, 'à', '0'));
        assert!(!shift_pair(Layout::Us, 'à', '0'));
    }

    #[test]
    fn doubled_letters_and_the_identity() {
        let us = model(Layout::Us);
        assert_eq!(us.align(&cs("hello"), &cs("hello")).cost, 0.0);
        assert_eq!(us.align(&cs("hello"), &cs("Hello")).cost, 0.0);
        let dbl = us.align(&cs("hello"), &cs("helllo"));
        let other = us.align(&cs("hello"), &cs("helzlo"));
        assert!(dbl.cost < other.cost);
    }
}
