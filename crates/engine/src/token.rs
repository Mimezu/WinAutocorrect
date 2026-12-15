//! Characters and small strings on the stack: the word as a fixed `[char; 32]` buffer, accent
//! stripping with a hand table (no crate), the token hash the window-word set uses, and the
//! optimal-string-alignment distance (one transposition counts as one edit).
//! Rule: nothing here allocates. Words longer than `MAX_WORD` are not corrected at all.
//! Pure parts (tested): all of it. Doc: docs/ENGINE.md §2.

/// Longest word the engine looks at, in characters. Longer tokens are left alone.
pub const MAX_WORD: usize = 32;

/// A word as characters on the stack.
#[derive(Clone, Copy)]
pub struct Chars {
    buf: [char; MAX_WORD],
    len: u8,
}

impl Chars {
    /// From a string; `None` when it has more than `MAX_WORD` characters.
    pub fn new(s: &str) -> Option<Chars> {
        let mut c = Chars { buf: ['\0'; MAX_WORD], len: 0 };
        for ch in s.chars() {
            if c.len as usize >= MAX_WORD {
                return None;
            }
            c.buf[c.len as usize] = ch;
            c.len += 1;
        }
        Some(c)
    }

    /// From a slice of characters (truncated to `MAX_WORD`).
    pub fn from_slice(s: &[char]) -> Chars {
        let mut c = Chars { buf: ['\0'; MAX_WORD], len: 0 };
        for &ch in s.iter().take(MAX_WORD) {
            c.buf[c.len as usize] = ch;
            c.len += 1;
        }
        c
    }

    pub fn as_slice(&self) -> &[char] {
        &self.buf[..self.len as usize]
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The same word in lowercase (one char per char; multi-char lowercasings keep the first).
    pub fn to_lower(&self) -> Chars {
        let mut out = *self;
        for ch in out.buf[..out.len as usize].iter_mut() {
            *ch = lower(*ch);
        }
        out
    }

    /// The accent-stripped skeleton (école -> ecole, cœur -> coeur): ligatures expand to two letters.
    pub fn skeleton(&self) -> Chars {
        self.expand_ligatures().map(strip_accent)
    }

    /// œ -> oe and æ -> ae, accents kept (so two words with one skeleton align letter by letter).
    pub fn expand_ligatures(&self) -> Chars {
        let mut out = Chars::default();
        for &ch in self.as_slice() {
            let pair = match ch {
                'œ' => Some(('o', 'e')),
                'Œ' => Some(('O', 'e')),
                'æ' => Some(('a', 'e')),
                'Æ' => Some(('A', 'e')),
                _ => None,
            };
            match pair {
                Some((a, b)) if (out.len as usize) + 2 <= MAX_WORD => {
                    out.buf[out.len as usize] = a;
                    out.buf[out.len as usize + 1] = b;
                    out.len += 2;
                }
                _ if (out.len as usize) < MAX_WORD => {
                    out.buf[out.len as usize] = ch;
                    out.len += 1;
                }
                _ => {}
            }
        }
        out
    }

    /// Apply a char function to every character.
    pub fn map(&self, f: impl Fn(char) -> char) -> Chars {
        let mut out = *self;
        for ch in out.buf[..out.len as usize].iter_mut() {
            *ch = f(*ch);
        }
        out
    }

    /// Append the characters into a String (the only allocation, done once per correction).
    pub fn push_to(&self, out: &mut String) {
        for &ch in self.as_slice() {
            out.push(ch);
        }
    }

    pub fn to_string_alloc(&self) -> String {
        let mut s = String::with_capacity(self.len() * 2);
        self.push_to(&mut s);
        s
    }

    /// Write the UTF-8 bytes into a fixed buffer; returns the byte length (≤ 128).
    pub fn utf8<'b>(&self, buf: &'b mut [u8; MAX_WORD * 4]) -> &'b [u8] {
        let mut n = 0;
        for &ch in self.as_slice() {
            n += ch.encode_utf8(&mut buf[n..]).len();
        }
        &buf[..n]
    }
}

impl Default for Chars {
    fn default() -> Self {
        Chars { buf: ['\0'; MAX_WORD], len: 0 }
    }
}

impl PartialEq for Chars {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl std::fmt::Debug for Chars {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.to_string_alloc())
    }
}

/// Lowercase one character (the first char of a multi-char lowercasing, which never happens for EN/FR).
pub fn lower(ch: char) -> char {
    if ch.is_ascii() {
        ch.to_ascii_lowercase()
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

/// Uppercase one character.
pub fn upper(ch: char) -> char {
    if ch.is_ascii() {
        ch.to_ascii_uppercase()
    } else {
        ch.to_uppercase().next().unwrap_or(ch)
    }
}

/// The unaccented base of a French (and common European) letter; other chars unchanged.
pub fn strip_accent(ch: char) -> char {
    match ch {
        'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a',
        'À' | 'Â' | 'Ä' | 'Á' | 'Ã' | 'Å' => 'A',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'î' | 'ï' | 'í' | 'ì' => 'i',
        'Î' | 'Ï' | 'Í' | 'Ì' => 'I',
        'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
        'Ô' | 'Ö' | 'Ó' | 'Ò' | 'Õ' => 'O',
        'ù' | 'û' | 'ü' | 'ú' => 'u',
        'Ù' | 'Û' | 'Ü' | 'Ú' => 'U',
        'ç' => 'c',
        'Ç' => 'C',
        'ÿ' | 'ý' => 'y',
        'Ÿ' | 'Ý' => 'Y',
        'ñ' => 'n',
        'Ñ' => 'N',
        _ => ch,
    }
}

/// True when the character is a letter (Unicode alphabetic).
pub fn is_letter(ch: char) -> bool {
    ch.is_alphabetic()
}

/// True when two characters differ only by an accent (e / é).
pub fn same_base(a: char, b: char) -> bool {
    a != b && strip_accent(lower(a)) == strip_accent(lower(b))
}

/// The hash of a token as the window-word set stores it: lowercased, FNV-1a over UTF-8.
/// The app must use this same function when it fills the set.
pub fn token_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut tmp = [0u8; 4];
    for ch in s.chars() {
        let lc = lower(ch);
        for &b in lc.encode_utf8(&mut tmp).as_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// The same hash over a lowercase char slice (no allocation).
pub fn hash_chars(s: &[char]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut tmp = [0u8; 4];
    for &ch in s {
        for &b in ch.encode_utf8(&mut tmp).as_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// Optimal string alignment distance (Levenshtein with adjacent transposition as one edit),
/// cut off at `max` (returns `max + 1` when the words are further apart).
pub fn osa_distance(a: &[char], b: &[char], max: usize) -> usize {
    let (n, m) = (a.len(), b.len());
    if n > MAX_WORD || m > MAX_WORD || n.abs_diff(m) > max {
        return max + 1;
    }
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }
    // (three rotating rows of the DP, banded to |i - j| <= max)
    let inf = max + 1;
    let mut rows = [[inf; MAX_WORD + 1]; 3];
    for j in 0..=m.min(max) {
        rows[0][j] = j;
    }
    for i in 1..=n {
        let cur = i % 3;
        let prev = (i + 2) % 3;
        let prev2 = (i + 1) % 3;
        let j_lo = i.saturating_sub(max).max(1);
        let j_hi = (i + max).min(m);
        rows[cur][j_lo - 1] = if j_lo == 1 { i } else { inf };
        if j_hi < m {
            rows[cur][j_hi + 1] = inf;
        }
        let mut row_min = if j_lo == 1 { i } else { inf };
        for j in j_lo..=j_hi {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            let mut v = (rows[prev][j] + 1).min(rows[cur][j - 1] + 1).min(rows[prev][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(rows[prev2][j - 2] + 1);
            }
            rows[cur][j] = v;
            row_min = row_min.min(v);
        }
        if row_min > max {
            return inf;
        }
    }
    rows[n % 3][m].min(inf)
}

/// `osa_distance(typed, form, max)` for many forms against one typed word, a column of the
/// table per machine word (Hyyrö 2003, with the transposition term): the same distances,
/// without decoding each form into a buffer first.
pub struct OsaPattern {
    ascii: [u64; 128],
    other: smallvec::SmallVec<[(char, u64); 4]>,
    m: usize,
}

impl OsaPattern {
    /// `None` for an empty or over-long word (use `osa_distance`).
    pub fn new(typed: &[char]) -> Option<OsaPattern> {
        let m = typed.len();
        if m == 0 || m > MAX_WORD {
            return None;
        }
        let mut p = OsaPattern { ascii: [0; 128], other: smallvec::SmallVec::new(), m };
        for (i, &c) in typed.iter().enumerate() {
            if (c as u32) < 128 {
                p.ascii[c as usize] |= 1 << i;
            } else if let Some(e) = p.other.iter_mut().find(|e| e.0 == c) {
                e.1 |= 1 << i;
            } else {
                p.other.push((c, 1 << i));
            }
        }
        Some(p)
    }

    #[inline]
    fn eq(&self, c: char) -> u64 {
        if (c as u32) < 128 { self.ascii[c as usize] } else { self.other.iter().find(|e| e.0 == c).map_or(0, |e| e.1) }
    }

    /// `osa_distance(typed, form, max)` where `form` has `n` chars (the caller counted them).
    pub fn distance(&self, form: &str, n: usize, max: usize) -> usize {
        let m = self.m;
        if n > MAX_WORD || n.abs_diff(m) > max {
            return max + 1;
        }
        if n == 0 {
            return m;
        }
        let top = 1u64 << (m - 1);
        let (mut vp, mut vn, mut d0, mut prev_eq) = (!0u64, 0u64, 0u64, 0u64);
        let mut dist = m;
        for (k, c) in form.chars().enumerate() {
            let eq = self.eq(c);
            let tr = ((!d0 & eq) << 1) & prev_eq;
            d0 = ((((eq & vp).wrapping_add(vp)) ^ vp) | eq | vn) | tr;
            let mut hp = vn | !(d0 | vp);
            let mut hn = d0 & vp;
            dist += (hp & top != 0) as usize;
            dist -= (hn & top != 0) as usize;
            hp = (hp << 1) | 1;
            hn <<= 1;
            vp = hn | !(d0 | hp);
            vn = hp & d0;
            prev_eq = eq;
            // (each later column moves the distance by one at most)
            if dist > max + (n - k - 1) {
                return max + 1;
            }
        }
        dist.min(max + 1)
    }
}

/// Shape of a word's casing, decided once per call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Casing {
    /// all lowercase letters
    Lower,
    /// First letter upper, the rest lower
    Capitalised,
    /// ALL letters upper (two or more letters)
    Upper,
    /// Capitals inside: BridgeControl, iOS, McDonald, THe
    Mixed,
    /// no letters at all
    NoLetters,
}

/// Classify the casing of a word.
pub fn casing(w: &[char]) -> Casing {
    let mut letters = 0;
    let mut uppers = 0;
    let mut first_upper = false;
    let mut later_upper = false;
    for (i, &ch) in w.iter().enumerate() {
        if !is_letter(ch) {
            continue;
        }
        letters += 1;
        if ch.is_uppercase() {
            uppers += 1;
            if i == 0 {
                first_upper = true;
            } else {
                later_upper = true;
            }
        }
    }
    if letters == 0 {
        Casing::NoLetters
    } else if uppers == 0 {
        Casing::Lower
    } else if uppers == letters && letters >= 2 {
        Casing::Upper
    } else if first_upper && !later_upper {
        Casing::Capitalised
    } else {
        Casing::Mixed
    }
}

/// A rough "could a person say this" check: vowels present, no run of 4+ consonants.
pub fn pronounceable(w: &[char]) -> bool {
    let mut vowels = 0;
    let mut run = 0;
    for &ch in w {
        let c = strip_accent(lower(ch));
        if !c.is_alphabetic() {
            continue;
        }
        if matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y') {
            vowels += 1;
            run = 0;
        } else {
            run += 1;
            if run >= 4 {
                return false;
            }
        }
    }
    vowels > 0
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_bit_parallel_distance_is_the_plain_one() {
        // (every pair of short words over a small alphabet, where transpositions and repeats
        // are common, plus random longer ones: the same distance at every cut-off)
        let alphabet = ['a', 'b', 'é', 'c'];
        let mut words: Vec<Vec<char>> = vec![Vec::new()];
        for len in 1..=4 {
            let mut next = Vec::new();
            for w in words.iter().filter(|w| w.len() == len - 1) {
                for &c in &alphabet {
                    let mut v = w.clone();
                    v.push(c);
                    next.push(v);
                }
            }
            words.extend(next);
        }
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut rnd = |k: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % k as u64) as usize
        };
        for _ in 0..3000 {
            let len = 5 + rnd(28);
            let w: Vec<char> = (0..len).map(|_| ['x', 'y', 'z', 'ü', 'e'][rnd(5)]).collect();
            words.push(w.clone());
            // (a near copy: a few edits of the same word)
            let mut v = w.clone();
            for _ in 0..1 + rnd(3) {
                let i = rnd(v.len().max(1));
                match rnd(4) {
                    0 if !v.is_empty() => {
                        v.remove(i);
                    }
                    1 => v.insert(i.min(v.len()), 'y'),
                    2 if i + 1 < v.len() => v.swap(i, i + 1),
                    _ if !v.is_empty() => v[i] = 'z',
                    _ => {}
                }
            }
            words.push(v);
        }
        let short: Vec<&Vec<char>> = words.iter().filter(|w| w.len() <= 4).collect();
        let mut pairs: Vec<(&Vec<char>, &Vec<char>)> = Vec::new();
        for a in &short {
            for b in &short {
                pairs.push((a, b));
            }
        }
        let long: Vec<&Vec<char>> = words.iter().filter(|w| w.len() > 4).collect();
        for k in 0..long.len() {
            pairs.push((long[k], long[k ^ 1]));
            pairs.push((long[k], long[(k * 7 + 3) % long.len()]));
        }
        for (a, b) in pairs {
            let Some(pat) = OsaPattern::new(a) else { continue };
            let text: String = b.iter().collect();
            for max in 0..=4 {
                assert_eq!(pat.distance(&text, b.len(), max), osa_distance(a, b, max), "{a:?} / {b:?} at {max}");
            }
        }
    }
    use super::*;

    fn cs(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn transposition_is_one_edit_and_the_cutoff_holds() {
        assert_eq!(osa_distance(&cs("teh"), &cs("the"), 2), 1);
        assert_eq!(osa_distance(&cs("mosiac"), &cs("mosaic"), 2), 1);
        assert_eq!(osa_distance(&cs("thorne"), &cs("throne"), 2), 1);
        assert_eq!(osa_distance(&cs("recieve"), &cs("receive"), 2), 1);
        assert_eq!(osa_distance(&cs("helo"), &cs("hello"), 2), 1);
        assert_eq!(osa_distance(&cs("hwllo"), &cs("hello"), 2), 1);
        assert_eq!(osa_distance(&cs("abcd"), &cs("badc"), 2), 2);
        assert_eq!(osa_distance(&cs("kitten"), &cs("sitting"), 2), 3);
        assert_eq!(osa_distance(&cs("a"), &cs("abcdef"), 2), 3);
        assert_eq!(osa_distance(&cs("école"), &cs("ecole"), 2), 1);
        assert_eq!(osa_distance(&cs(""), &cs("ab"), 2), 2);
    }

    #[test]
    fn accents_strip_to_their_base_letters() {
        let w = Chars::new("déjà").unwrap();
        assert_eq!(w.skeleton().to_string_alloc(), "deja");
        assert_eq!(Chars::new("Être").unwrap().skeleton().to_string_alloc(), "Etre");
        assert_eq!(Chars::new("ça").unwrap().skeleton().to_string_alloc(), "ca");
        assert_eq!(Chars::new("cœur").unwrap().skeleton().to_string_alloc(), "coeur");
        assert_eq!(Chars::new("coeur").unwrap().skeleton().to_string_alloc(), "coeur");
        assert_eq!(Chars::new("Œuvre").unwrap().skeleton().to_string_alloc(), "Oeuvre");
        assert!(same_base('e', 'é'));
        assert!(!same_base('e', 'e'));
        assert!(!same_base('e', 'a'));
    }

    #[test]
    fn casing_shapes_are_recognised() {
        assert_eq!(casing(&cs("hello")), Casing::Lower);
        assert_eq!(casing(&cs("Hello")), Casing::Capitalised);
        assert_eq!(casing(&cs("HELLO")), Casing::Upper);
        assert_eq!(casing(&cs("MKO")), Casing::Upper);
        assert_eq!(casing(&cs("BridgeControl")), Casing::Mixed);
        assert_eq!(casing(&cs("iOS")), Casing::Mixed);
        assert_eq!(casing(&cs("THe")), Casing::Mixed);
        assert_eq!(casing(&cs("É")), Casing::Capitalised);
        assert_eq!(casing(&cs("123")), Casing::NoLetters);
        assert_eq!(casing(&cs("Kael'thas")), Casing::Capitalised);
    }

    #[test]
    fn the_token_hash_ignores_case_and_matches_the_char_version() {
        assert_eq!(token_hash("Thrallmar"), token_hash("thrallmar"));
        assert_eq!(token_hash("École"), hash_chars(&cs("école")));
        assert_ne!(token_hash("a"), token_hash("b"));
    }

    #[test]
    fn long_words_do_not_fit() {
        assert!(Chars::new(&"a".repeat(32)).is_some());
        assert!(Chars::new(&"a".repeat(33)).is_none());
    }

    #[test]
    fn pronounceable_shapes() {
        assert!(pronounceable(&cs("Thrallmar")));
        assert!(pronounceable(&cs("Veyrith")));
        assert!(!pronounceable(&cs("xkcdq")));
        assert!(!pronounceable(&cs("bcdfg")));
    }

    #[test]
    fn osa_distance_handles_overlong_words_without_panicking() {
        let a: Vec<char> = std::iter::repeat_n('a', MAX_WORD + 5).collect();
        let b: Vec<char> = std::iter::repeat_n('a', MAX_WORD + 5).collect();
        assert_eq!(osa_distance(&a, &b, 2), 3);
    }
}
