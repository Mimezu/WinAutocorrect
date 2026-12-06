//! Builds the sentence-level test set: takes clean sentences and puts one error in each, of a
//! known type at a known word, so the bench can say which errors the second look repairs and
//! how often it changes a word that was right. Errors: keyboard slips (a neighbouring key, two
//! letters swapped, a letter dropped or doubled), an extra neighbouring key (to -> tyo), a swap
//! inside a confusion set, a dropped apostrophe, a verb agreement slip, and the French
//! homophones and -er / -é endings. Deterministic: the same seed gives the same set.
//! Pure parts (tested): everything (the lexicon comes in as closures).

use crate::confusion::{Confusions, Kind, Lang, bare_forms, participle, third_person};
use crate::words::{Shape, Word, fold, recase, shape, split};

/// xorshift64*: small, seedable, good enough to shuffle test rows.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number in 0..n (n > 0).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() >> 11) as usize % n.max(1)
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// The error types of the set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ErrorType {
    SlipLong,
    SlipShort,
    ExtraKey,
    Confusion,
    Apostrophe,
    Agreement,
    FrHomophone,
    FrParticiple,
}

impl ErrorType {
    pub const ALL: [ErrorType; 8] = [ErrorType::SlipLong, ErrorType::SlipShort, ErrorType::ExtraKey, ErrorType::Confusion, ErrorType::Apostrophe, ErrorType::Agreement, ErrorType::FrHomophone, ErrorType::FrParticiple];

    pub fn name(self) -> &'static str {
        match self {
            ErrorType::SlipLong => "slip-long",
            ErrorType::SlipShort => "slip-short",
            ErrorType::ExtraKey => "extra-key",
            ErrorType::Confusion => "confusion",
            ErrorType::Apostrophe => "apostrophe",
            ErrorType::Agreement => "agreement",
            ErrorType::FrHomophone => "fr-homophone",
            ErrorType::FrParticiple => "fr-participle",
        }
    }

    pub fn parse(s: &str) -> Option<ErrorType> {
        ErrorType::ALL.into_iter().find(|t| t.name() == s)
    }
}

const ROWS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];

/// The keys next to an ASCII letter on a QWERTY board (same row, and the rows above and below).
pub fn adjacent(c: char) -> Vec<char> {
    let mut out = Vec::new();
    for (r, row) in ROWS.iter().enumerate() {
        let Some(x) = row.find(c) else { continue };
        let keys: Vec<char> = row.chars().collect();
        if x > 0 {
            out.push(keys[x - 1]);
        }
        if x + 1 < keys.len() {
            out.push(keys[x + 1]);
        }
        // (each row sits half a key to the right of the one above)
        if r > 0 {
            let up: Vec<char> = ROWS[r - 1].chars().collect();
            out.extend([x, x + 1].iter().filter_map(|&k| up.get(k).copied()));
        }
        if r + 1 < ROWS.len() {
            let down: Vec<char> = ROWS[r + 1].chars().collect();
            out.extend([x.wrapping_sub(1), x].iter().filter_map(|&k| down.get(k).copied()));
        }
    }
    out
}

/// One keyboard slip in a lowercase word: a neighbouring key, two letters swapped, a letter
/// dropped, a letter doubled. The first letter is kept (most slips are inside the word).
pub fn slip(word: &str, rng: &mut Rng) -> Option<String> {
    let w: Vec<char> = word.chars().collect();
    if w.len() < 3 {
        return None;
    }
    for _ in 0..12 {
        let i = 1 + rng.below(w.len() - 1);
        let mut v = w.clone();
        match rng.below(4) {
            0 => {
                let adj = adjacent(w[i]);
                if adj.is_empty() {
                    continue;
                }
                v[i] = adj[rng.below(adj.len())];
            }
            1 => {
                if i + 1 >= w.len() || w[i] == w[i + 1] {
                    continue;
                }
                v.swap(i, i + 1);
            }
            2 => {
                v.remove(i);
            }
            _ => v.insert(i, w[i]),
        }
        if v != w {
            return Some(v.into_iter().collect());
        }
    }
    None
}

/// An extra key next to one of the word's letters, typed with it: to -> tyo, the -> thje.
pub fn extra_key(word: &str, rng: &mut Rng) -> Option<String> {
    let w: Vec<char> = word.chars().collect();
    for _ in 0..12 {
        let i = rng.below(w.len().max(1));
        let adj = adjacent(*w.get(i)?);
        if adj.is_empty() {
            continue;
        }
        let key = adj[rng.below(adj.len())];
        let mut v = w.clone();
        // (after the first letter: the first key of a word is rarely the wrong one)
        let at = if i == 0 || rng.below(2) == 0 { i + 1 } else { i };
        v.insert(at, key);
        return Some(v.into_iter().collect());
    }
    None
}

/// What the builder needs to know about words.
pub struct Lexicon<'a> {
    /// The form (lowercase) is a word of either language.
    pub known: &'a dyn Fn(&str) -> bool,
    /// The form is an English word frequent enough to be a verb form worth proposing.
    pub english: &'a dyn Fn(&str) -> bool,
    /// The form is a French word.
    pub french: &'a dyn Fn(&str) -> bool,
}

/// One possible error: the word index, the type, and the core as it would be typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub word: usize,
    pub kind: ErrorType,
    pub typed: String,
}

/// Every error this sentence can carry (one per word and type; the slips are drawn from `rng`).
pub fn sites(sentence: &str, lang: Lang, table: &Confusions, lex: &Lexicon, rng: &mut Rng) -> Vec<Site> {
    let words = split(sentence);
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let core = w.core(sentence);
        if core.is_empty() {
            continue;
        }
        let sh = shape(core);
        // a capital inside a sentence is a name: never a test word
        if sh == Shape::Other || (sh == Shape::Capitalised && i > 0 && !words[i - 1].ends_sentence) {
            continue;
        }
        let folded = fold(core);
        let mut add = |kind: ErrorType, typed: String| {
            if typed != core {
                out.push(Site { word: i, kind, typed });
            }
        };
        // the table, backwards: the clean word is the intended one
        let set_kind = if lang == Lang::En { ErrorType::Confusion } else { ErrorType::FrHomophone };
        let alts: Vec<&str> = table.alternatives(&folded, lang).iter().filter(|a| a.kind == Kind::Set).map(|a| a.to.as_str()).collect();
        if !alts.is_empty() {
            add(set_kind, recase(core, alts[rng.below(alts.len())]));
        }
        if lang == Lang::En {
            let mut bare: Vec<&str> = table.entries(Lang::En).filter(|(_, alts)| alts.iter().any(|a| a.kind == Kind::Apostrophe && fold(&a.to) == folded)).map(|(k, _)| k).collect();
            bare.sort_unstable();
            if let Some(b) = bare.first() {
                add(ErrorType::Apostrophe, recase(core, b));
            }
            if i > 0 && !words[i - 1].has_trailing_punct() && sh == Shape::Lower {
                let prev = fold(words[i - 1].core(sentence));
                let wrong: Vec<String> = if table.is_subj3(&prev) {
                    let mut v = bare_forms(&folded);
                    v.extend(agreement_partner(table, &prev, &folded, lex));
                    v
                } else if table.is_subjn(&prev) {
                    let mut v = third_person(&folded);
                    v.extend(agreement_partner(table, &prev, &folded, lex));
                    v
                } else {
                    Vec::new()
                };
                // kept only when the rule would propose the clean word back
                for cand in wrong {
                    let mut back = Vec::new();
                    table.agreement(&prev, &cand, lex.english, &mut back);
                    if (lex.english)(&cand) && back.contains(&folded) {
                        add(ErrorType::Agreement, cand);
                        break;
                    }
                }
            }
        }
        if lang == Lang::Fr
            && sh == Shape::Lower
            && (lex.french)(&folded)
            && let Some(alt) = participle(&folded)
            && (lex.french)(&alt)
        {
            add(ErrorType::FrParticiple, alt);
        }
        // keyboard slips: lowercase ASCII words only (the board above is ASCII)
        if sh == Shape::Lower && core.chars().all(|c| c.is_ascii_lowercase()) && (lex.known)(&folded) {
            let n = core.len();
            let draw = |f: &dyn Fn(&str, &mut Rng) -> Option<String>, rng: &mut Rng| (0..6).find_map(|_| f(core, rng).filter(|t| !(lex.known)(t)));
            if n >= 3 {
                let kind = if n >= 5 { ErrorType::SlipLong } else { ErrorType::SlipShort };
                if let Some(t) = draw(&slip, rng) {
                    add(kind, t);
                }
            }
            if (2..=5).contains(&n)
                && let Some(t) = draw(&extra_key, rng)
            {
                add(ErrorType::ExtraKey, t);
            }
        }
    }
    out
}

/// The irregular partner of a verb form (do / does, have / has), tried both ways.
fn agreement_partner(table: &Confusions, prev: &str, word: &str, lex: &Lexicon) -> Vec<String> {
    // the table answers "what should `x` be after `prev`"; the wrong form is the one whose
    // answer is `word`: ask with the other kind of subject
    let other = if table.is_subj3(prev) { "they" } else { "it" };
    let mut v = Vec::new();
    table.agreement(other, word, lex.english, &mut v);
    v
}

/// Cut running text into sentences (the tokens up to and including a sentence end).
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let words: Vec<Word> = split(line);
        let mut from = 0;
        for (i, w) in words.iter().enumerate() {
            if w.ends_sentence || i + 1 == words.len() {
                out.push(line[words[from].start..w.end].to_string());
                from = i + 1;
            }
        }
    }
    out
}

/// The sentence with the core of word `i` replaced.
pub fn with_word(sentence: &str, i: usize, core: &str) -> String {
    let w = split(sentence)[i];
    format!("{}{}{}", &sentence[..w.core_start], core, &sentence[w.core_end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rng_is_repeatable() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        let xs: Vec<usize> = (0..20).map(|_| a.below(100)).collect();
        let ys: Vec<usize> = (0..20).map(|_| b.below(100)).collect();
        assert_eq!(xs, ys);
        assert!(xs.iter().any(|x| *x != xs[0]));
        let mut v: Vec<u32> = (0..10).collect();
        a.shuffle(&mut v);
        let mut sorted = v.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..10).collect::<Vec<u32>>());
    }

    #[test]
    fn neighbours_on_the_board() {
        let t = adjacent('t');
        for k in ['r', 'y', 'f', 'g'] {
            assert!(t.contains(&k), "{k}");
        }
        assert!(adjacent('o').contains(&'p') && adjacent('o').contains(&'i') && adjacent('o').contains(&'l'));
        assert!(adjacent('é').is_empty());
        assert!(adjacent('a').contains(&'q') && adjacent('a').contains(&'s') && adjacent('a').contains(&'z'));
    }

    #[test]
    fn slips_are_one_edit_and_keep_the_first_letter() {
        let mut rng = Rng::new(3);
        for _ in 0..200 {
            let s = slip("keyboard", &mut rng).unwrap();
            assert_ne!(s, "keyboard");
            assert!(s.starts_with('k'));
            assert!((s.len() as i32 - 8).abs() <= 1);
        }
        assert_eq!(slip("to", &mut rng), None);
    }

    #[test]
    fn an_extra_key_adds_one_neighbour() {
        let mut rng = Rng::new(5);
        for _ in 0..100 {
            let s = extra_key("to", &mut rng).unwrap();
            assert_eq!(s.len(), 3);
            assert!(s.starts_with('t'));
        }
    }

    fn lex_for_tests() -> (impl Fn(&str) -> bool, impl Fn(&str) -> bool, impl Fn(&str) -> bool) {
        let known = |w: &str| matches!(w, "their" | "house" | "it" | "starts" | "start" | "to" | "work" | "they" | "don't" | "like" | "likes" | "the" | "is" | "big");
        let english = |w: &str| matches!(w, "starts" | "start" | "work" | "works" | "like" | "likes");
        let french = |w: &str| matches!(w, "mangé" | "manger" | "a" | "il");
        (known, english, french)
    }

    #[test]
    fn english_sites() {
        let (known, english, french) = lex_for_tests();
        let lex = Lexicon { known: &known, english: &english, french: &french };
        let table = Confusions::shipped();
        let mut rng = Rng::new(1);
        let s = "Their house is big. It starts to work, they don't like Tom.";
        let got = sites(s, Lang::En, &table, &lex, &mut rng);
        let has = |word: usize, kind: ErrorType, typed: &str| got.iter().any(|x| x.word == word && x.kind == kind && x.typed == typed);
        assert!(got.iter().any(|x| x.word == 0 && x.kind == ErrorType::Confusion && (x.typed == "There" || x.typed == "They're")));
        assert!(has(5, ErrorType::Agreement, "start"));
        assert!(has(9, ErrorType::Apostrophe, "dont"));
        assert!(got.iter().any(|x| x.word == 6 && x.kind == ErrorType::Confusion));
        assert!(got.iter().any(|x| x.word == 1 && x.kind == ErrorType::SlipLong));
        // the name is never a test word, and "like" after "don't" is not after a subject
        assert!(!got.iter().any(|x| x.word == 11));
        assert!(!got.iter().any(|x| x.word == 10 && x.kind == ErrorType::Agreement));
        // every slip is a non-word
        assert!(got.iter().filter(|x| matches!(x.kind, ErrorType::SlipLong | ErrorType::SlipShort | ErrorType::ExtraKey)).all(|x| !known(&x.typed)));
    }

    #[test]
    fn the_bare_form_after_they_takes_an_s() {
        let (known, english, french) = lex_for_tests();
        let lex = Lexicon { known: &known, english: &english, french: &french };
        let table = Confusions::shipped();
        let got = sites("So they like it.", Lang::En, &table, &lex, &mut Rng::new(2));
        assert!(got.iter().any(|x| x.word == 2 && x.kind == ErrorType::Agreement && x.typed == "likes"));
    }

    #[test]
    fn french_sites() {
        let (known, english, french) = lex_for_tests();
        let lex = Lexicon { known: &known, english: &english, french: &french };
        let table = Confusions::shipped();
        let got = sites("Il a mangé.", Lang::Fr, &table, &lex, &mut Rng::new(1));
        assert!(got.iter().any(|x| x.word == 1 && x.kind == ErrorType::FrHomophone && x.typed == "à"));
        assert!(got.iter().any(|x| x.word == 2 && x.kind == ErrorType::FrParticiple && x.typed == "manger"));
    }

    #[test]
    fn sentences_and_replacement() {
        let s = sentences("One two. Three four! Five\n# note\nSix seven.");
        assert_eq!(s, ["One two.", "Three four!", "Five", "Six seven."]);
        assert_eq!(with_word("It starts, (now).", 1, "start"), "It start, (now).");
    }
}
