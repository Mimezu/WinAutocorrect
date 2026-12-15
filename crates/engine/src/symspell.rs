//! SymSpell, hand-rolled: every dictionary word is indexed under the hashes of its prefix
//! (first 7 letters) with up to two letters deleted; at lookup the typed word's prefix deletes
//! are hashed the same way, the hits are verified with the real OSA distance, and that is the
//! candidate list. Distance 2 is indexed only for words frequent enough to be worth it; the rest
//! get distance 1. Lookup cost does not depend on the dictionary size.
//! Long words may be verified at a larger distance than the prefix lookup (`verify_d`): the
//! prefix narrows the words, the full words may then differ by one more slip further on.
//! Pure parts (tested): delete generation, build + query on a small lexicon. Doc: docs/ENGINE.md §3.

use smallvec::SmallVec;

use crate::data::{Bytes, HashIndex, HashIndexBuilder};
use crate::lexicon::Lexicon;
use crate::token::{Chars, MAX_WORD, OsaPattern, hash_chars, osa_distance};

/// Only the first `PREFIX` letters are indexed (SymSpell's prefix trick keeps the index bounded).
pub const PREFIX: usize = 7;

/// Most words verified per lookup before giving up (bounds the worst case).
const MAX_VERIFY: usize = 4000;

/// Call `f(hash)` for the prefix of `word` and each of its deletes up to `max_d` (1 or 2).
pub fn for_each_delete(word: &[char], max_d: usize, mut f: impl FnMut(u64)) {
    let p = &word[..word.len().min(PREFIX)];
    let n = p.len();
    f(hash_chars(p));
    if n < 2 || max_d == 0 {
        return;
    }
    let mut buf = [' '; PREFIX];
    // distance 1
    for i in 0..n {
        let mut k = 0;
        for (j, &c) in p.iter().enumerate() {
            if j != i {
                buf[k] = c;
                k += 1;
            }
        }
        // (deleting one of two equal neighbours gives the same string; the index dedups on build
        // and a repeated probe at lookup only costs a few nanoseconds)
        f(hash_chars(&buf[..k]));
    }
    if n < 3 || max_d < 2 {
        return;
    }
    for i in 0..n {
        for i2 in i + 1..n {
            let mut k = 0;
            for (j, &c) in p.iter().enumerate() {
                if j != i && j != i2 {
                    buf[k] = c;
                    k += 1;
                }
            }
            f(hash_chars(&buf[..k]));
        }
    }
}

/// Builds the index.
#[derive(Default)]
pub struct SymSpellBuilder {
    inner: HashIndexBuilder,
}

impl SymSpellBuilder {
    /// Index one lowercase form at the given maximum delete distance.
    pub fn add(&mut self, id: u32, form: &str, max_d: usize) {
        self.add_weighted(id, form, max_d, 0);
    }

    /// Index one lowercase form with a frequency weight so buckets stay sorted by frequency desc.
    pub fn add_weighted(&mut self, id: u32, form: &str, max_d: usize, weight: u32) {
        let Some(w) = Chars::new(form) else { return };
        let w = w.as_slice();
        for_each_delete(w, max_d, |h| self.inner.insert_weighted(h, id, weight));
    }

    pub fn entries(&self) -> usize {
        self.inner.len()
    }

    pub fn finish(self) -> Vec<u8> {
        self.inner.finish(0.75)
    }
}

/// The read side.
pub struct SymSpell {
    index: HashIndex,
}

/// A candidate: its id and its OSA distance from the typed word.
pub type Hit = (u32, u8);

impl SymSpell {
    pub fn open(bytes: Bytes) -> std::io::Result<SymSpell> {
        Ok(SymSpell { index: HashIndex::open(bytes, "symspell.idx")? })
    }

    pub fn size_bytes(&self) -> usize {
        self.index.size_bytes()
    }

    pub fn keys(&self) -> u64 {
        self.index.keys()
    }

    /// Candidates within `max_d` (1 or 2) of the lowercase `typed`, verified, deduplicated.
    /// Returns how many hash hits were verified (for diagnostics).
    pub fn candidates(&self, lex: &Lexicon, typed: &[char], max_d: usize, out: &mut SmallVec<[Hit; 64]>) -> usize {
        self.candidates_verified_at(lex, typed, max_d, max_d, out)
    }

    /// The same lookup (prefix deletes up to `max_d`), with the whole words verified up to
    /// `verify_d` (>= `max_d`): three slips in a long word, two of them past the prefix.
    pub fn candidates_verified_at(&self, lex: &Lexicon, typed: &[char], max_d: usize, verify_d: usize, out: &mut SmallVec<[Hit; 64]>) -> usize {
        let verify_d = verify_d.max(max_d);
        let mut ids: SmallVec<[u32; 256]> = SmallVec::new();
        for_each_delete(typed, max_d, |h| {
            self.index.for_each(h, |id| {
                if ids.len() < MAX_VERIFY {
                    ids.push(id);
                }
            });
        });
        ids.sort_unstable();
        ids.dedup();
        let verified = ids.len();
        let pattern = OsaPattern::new(typed);
        let mut buf = [' '; MAX_WORD];
        for &id in &ids {
            let bl = lex.form_byte_len(id);
            if bl < typed.len().saturating_sub(verify_d) || bl > (typed.len() + verify_d) * 3 {
                continue;
            }
            let form = lex.form(id);
            let d = if let Some(pat) = &pattern {
                // (the same test and distance as below, with no buffer)
                let n = if form.is_ascii() { form.len() } else { form.chars().count() };
                if n > MAX_WORD || n.abs_diff(typed.len()) > verify_d {
                    continue;
                }
                pat.distance(form, n, verify_d)
            } else {
                let mut n = 0;
                let mut too_long = false;
                for ch in form.chars() {
                    if n >= MAX_WORD {
                        too_long = true;
                        break;
                    }
                    buf[n] = ch;
                    n += 1;
                }
                if too_long || n.abs_diff(typed.len()) > verify_d {
                    continue;
                }
                osa_distance(typed, &buf[..n], verify_d)
            };
            if d >= 1 && d <= verify_d {
                out.push((id, d as u8));
            }
        }
        verified
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::{LANG_EN, LANG_FR, LexiconBuilder, Row};

    fn lex(words: &[(&str, f32)]) -> Lexicon {
        let mut b = LexiconBuilder::default();
        for (w, f) in words {
            b.add(&Row { form: w, lang: LANG_EN | LANG_FR, fpm: *f, flags: 0 });
        }
        let (f, s) = b.finish().unwrap();
        Lexicon::open(Bytes::Owned(f), Bytes::Owned(s)).unwrap()
    }

    fn index(lx: &Lexicon) -> SymSpell {
        let mut b = SymSpellBuilder::default();
        for id in 0..lx.len() as u32 {
            b.add(id, lx.form(id), 2);
        }
        SymSpell::open(Bytes::Owned(b.finish())).unwrap()
    }

    fn cs(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn deletes_of_a_short_word() {
        let mut hs = Vec::new();
        for_each_delete(&cs("the"), 2, |h| hs.push(h));
        // "the", "he", "te", "th", "e", "h", "t"
        assert_eq!(hs.len(), 7);
        assert!(hs.contains(&hash_chars(&cs("th"))));
        assert!(hs.contains(&hash_chars(&cs("e"))));
        let mut d1 = Vec::new();
        for_each_delete(&cs("the"), 1, |h| d1.push(h));
        assert_eq!(d1.len(), 4);
    }

    #[test]
    fn only_the_prefix_is_deleted() {
        let mut hs = Vec::new();
        for_each_delete(&cs("international"), 2, |h| hs.push(h));
        // prefix "interna": 1 + 7 + 21
        assert_eq!(hs.len(), 29);
    }

    #[test]
    fn typos_find_their_words_at_the_right_distance() {
        let lx = lex(&[("the", 50000.0), ("then", 2000.0), ("they", 7000.0), ("mosaic", 5.0), ("music", 300.0), ("throne", 20.0), ("international", 200.0), ("hello", 400.0)]);
        let ss = index(&lx);
        let find = |typed: &str, max_d: usize| {
            let mut out: SmallVec<[Hit; 64]> = SmallVec::new();
            ss.candidates(&lx, &cs(typed), max_d, &mut out);
            let mut v: Vec<(String, u8)> = out.iter().map(|(id, d)| (lx.form(*id).to_string(), *d)).collect();
            v.sort();
            v
        };
        assert!(find("teh", 1).contains(&("the".to_string(), 1)));
        assert!(find("mosiac", 2).contains(&("mosaic".to_string(), 1)));
        assert!(find("thorne", 2).contains(&("throne".to_string(), 1)));
        assert!(find("internationnal", 2).contains(&("international".to_string(), 1)));
        assert!(find("intrenationla", 2).contains(&("international".to_string(), 2)));
        assert!(find("helo", 1).contains(&("hello".to_string(), 1)));
        assert!(find("xyzzy", 2).is_empty());
        assert!(find("the", 2).iter().all(|(w, _)| w != "the"), "the word itself is not a candidate");
        assert!(find("muisc", 1).contains(&("music".to_string(), 1)));
    }
}
