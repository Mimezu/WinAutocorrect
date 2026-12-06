//! Capitals (02 §6): sentence starts, the English "I", THe -> The, a Caps Lock slip (hELLO),
//! forced casings and dictionary casings (paris -> Paris). The one rule above all others:
//! existing capitals are never lowered. Everything here only adds capitals.
//! Pure parts (tested): each pattern. Doc: docs/ENGINE.md §5.

use crate::lexicon::Lexicon;
use crate::token::{Casing, Chars, casing, upper};

/// The English first person forms that get their capital (02 §6.2), with both apostrophes.
pub fn english_i(typed: &str) -> Option<&'static str> {
    Some(match typed {
        "i" => "I",
        "i'm" => "I'm",
        "i’m" => "I’m",
        "i've" => "I've",
        "i’ve" => "I’ve",
        "i'll" => "I'll",
        "i’ll" => "I’ll",
        "i'd" => "I'd",
        "i’d" => "I’d",
        _ => return None,
    })
}

/// English contractions typed without their apostrophe (im -> I'm, dont -> don't), lowercase in,
/// lowercase out (except I'm, I've). Only forms that are not words of their own: ill, well, were,
/// wed, hell, shell, id, its, lets, hows stay out (they need the sentence to decide).
pub fn contraction(lower: &str) -> Option<&'static str> {
    Some(match lower {
        "im" => "I'm",
        "ive" => "I've",
        "dont" => "don't",
        "doesnt" => "doesn't",
        "didnt" => "didn't",
        "cant" => "can't",
        "couldnt" => "couldn't",
        "shouldnt" => "shouldn't",
        "wouldnt" => "wouldn't",
        "wont" => "won't",
        "mustnt" => "mustn't",
        "neednt" => "needn't",
        "isnt" => "isn't",
        "arent" => "aren't",
        "wasnt" => "wasn't",
        "werent" => "weren't",
        "hasnt" => "hasn't",
        "havent" => "haven't",
        "hadnt" => "hadn't",
        "aint" => "ain't",
        "youre" => "you're",
        "youve" => "you've",
        "youll" => "you'll",
        "theyre" => "they're",
        "theyve" => "they've",
        "theyll" => "they'll",
        "weve" => "we've",
        "itll" => "it'll",
        "thats" => "that's",
        "whats" => "what's",
        "wheres" => "where's",
        "theres" => "there's",
        "heres" => "here's",
        "whos" => "who's",
        "hes" => "he's",
        "shes" => "she's",
        "couldve" => "could've",
        "shouldve" => "should've",
        "wouldve" => "would've",
        _ => return None,
    })
}

/// French elisions typed without their apostrophe (cest -> c'est, jai -> j'ai), for unambiguous
/// non-words only ("quelle" is omitted because it is a real word).
pub fn french_elision(lower: &str) -> Option<&'static str> {
    Some(match lower {
        "cest" => "c'est",
        "jai" => "j'ai",
        "quil" => "qu'il",
        "quils" => "qu'ils",
        "daccord" => "d'accord",
        "aujourdhui" => "aujourd'hui",
        "sest" => "s'est",
        "lhomme" => "l'homme",
        "cetait" | "cétait" => "c'était",
        "jetais" | "jétais" => "j'étais",
        "netait" | "nétait" => "n'était",
        "jy" => "j'y",
        "ny" => "n'y",
        "sils" => "s'ils",
        _ => return None,
    })
}

/// The word with its first letter in uppercase (the rest untouched).
pub fn capitalise(w: &[char]) -> String {
    let mut s = String::with_capacity(w.len() * 2);
    for (i, &c) in w.iter().enumerate() {
        s.push(if i == 0 { upper(c) } else { c });
    }
    s
}

/// THe -> The: exactly the first two letters are capitals, the rest lowercase, three or more
/// letters, and the lowercase form is a known word.
pub fn two_capitals(w: &[char], lex: &Lexicon) -> Option<String> {
    if w.len() < 3 || !w.iter().all(|c| c.is_alphabetic()) {
        return None;
    }
    if !(w[0].is_uppercase() && w[1].is_uppercase() && w[2..].iter().all(|c| c.is_lowercase())) {
        return None;
    }
    known_lower(w, lex)?;
    Some(capitalise(Chars::from_slice(w).to_lower().as_slice()))
}

/// hELLO -> Hello: the first letter lowercase and every other letter uppercase, three or more
/// letters, lowercase form known. Only used while Caps Lock is on.
pub fn caps_lock_slip(w: &[char], lex: &Lexicon) -> Option<String> {
    if w.len() < 3 || !w.iter().all(|c| c.is_alphabetic()) {
        return None;
    }
    if !(w[0].is_lowercase() && w[1..].iter().all(|c| c.is_uppercase())) {
        return None;
    }
    known_lower(w, lex)?;
    Some(capitalise(Chars::from_slice(w).to_lower().as_slice()))
}

fn known_lower(w: &[char], lex: &Lexicon) -> Option<u32> {
    let lower = Chars::from_slice(w).to_lower();
    let mut buf = [0u8; crate::token::MAX_WORD * 4];
    lex.lookup(lower.utf8(&mut buf))
}

/// Should a forced casing replace what was typed? Not when the user is shouting (ALL-CAPS
/// longer than the entry's own capitals: 02 §6.5).
pub fn apply_forced_casing<'a>(typed: &[char], forced: &'a str) -> Option<&'a str> {
    let forced_chars: Vec<char> = forced.chars().collect();
    if typed == forced_chars.as_slice() {
        return None;
    }
    if casing(typed) == Casing::Upper {
        let forced_caps = forced_chars.iter().filter(|c| c.is_uppercase()).count();
        if typed.iter().filter(|c| c.is_alphabetic()).count() > forced_caps {
            return None;
        }
    }
    Some(forced)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Bytes;
    use crate::lexicon::{LANG_EN, LexiconBuilder, Row};

    fn lex() -> Lexicon {
        let mut b = LexiconBuilder::default();
        for w in ["the", "hello", "world"] {
            b.add(&Row { form: w, lang: LANG_EN, fpm: 100.0, flags: 0 });
        }
        let (f, s) = b.finish().unwrap();
        Lexicon::open(Bytes::Owned(f), Bytes::Owned(s)).unwrap()
    }

    fn cs(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn english_i_forms() {
        assert_eq!(english_i("i"), Some("I"));
        assert_eq!(english_i("i'm"), Some("I'm"));
        assert_eq!(english_i("i’ve"), Some("I’ve"));
        assert_eq!(english_i("i'd"), Some("I'd"));
        assert_eq!(english_i("il"), None);
        assert_eq!(english_i("I"), None);
    }

    #[test]
    fn two_capitals_fix_known_words_only() {
        let lx = lex();
        assert_eq!(two_capitals(&cs("THe"), &lx), Some("The".into()));
        assert_eq!(two_capitals(&cs("HEllo"), &lx), Some("Hello".into()));
        assert_eq!(two_capitals(&cs("THrallmar"), &lx), None, "unknown: an intended shape");
        assert_eq!(two_capitals(&cs("THE"), &lx), None);
        assert_eq!(two_capitals(&cs("The"), &lx), None);
        assert_eq!(two_capitals(&cs("ThE"), &lx), None);
    }

    #[test]
    fn caps_lock_slips() {
        let lx = lex();
        assert_eq!(caps_lock_slip(&cs("hELLO"), &lx), Some("Hello".into()));
        assert_eq!(caps_lock_slip(&cs("wORLD"), &lx), Some("World".into()));
        assert_eq!(caps_lock_slip(&cs("hELLo"), &lx), None);
        assert_eq!(caps_lock_slip(&cs("tHRALLMAR"), &lx), None);
    }

    #[test]
    fn forced_casing_respects_shouting() {
        assert_eq!(apply_forced_casing(&cs("ios"), "iOS"), Some("iOS"));
        assert_eq!(apply_forced_casing(&cs("Ios"), "iOS"), Some("iOS"));
        assert_eq!(apply_forced_casing(&cs("iOS"), "iOS"), None);
        assert_eq!(apply_forced_casing(&cs("IOS"), "iOS"), None, "three capitals > the entry's two: shouting");
        assert_eq!(apply_forced_casing(&cs("MKO"), "MKO"), None);
        assert_eq!(apply_forced_casing(&cs("mosaic"), "Mosaic"), Some("Mosaic"));
        assert_eq!(apply_forced_casing(&cs("MOSAIC"), "Mosaic"), None);
    }

    #[test]
    fn capitalise_keeps_the_rest() {
        assert_eq!(capitalise(&cs("école")), "École");
        assert_eq!(capitalise(&cs("thrallmar")), "Thrallmar");
    }
}
