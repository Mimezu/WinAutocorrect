//! Character-trigram language identification for unknown words: two tiny models (EN, FR) trained
//! from the lexicon weighted by frequency, over a 40-symbol alphabet (a–z, twelve French accented
//! letters, a boundary and "other"). The output is the mean log-probability per trigram in each
//! language; the protection score reads "looks like neither" and "looks strongly like EN/FR" from it.
//! Pure parts (tested): the alphabet, training, scoring. Doc: docs/ENGINE.md §4.

use std::io;

use crate::data::{Bytes, Out, check_magic, u16_at};
use crate::lexicon::{LANG_EN, LANG_FR};
use crate::token::lower;

const SYMBOLS: usize = 40;
const TRIGRAMS: usize = SYMBOLS * SYMBOLS * SYMBOLS;
const LID_MAGIC: &[u8; 8] = b"WACCLID1";
const LID_VERSION: u32 = 1;
const BOUNDARY: usize = 0;
const OTHER: usize = 1;

fn symbol(ch: char) -> usize {
    let c = lower(ch);
    match c {
        'a'..='z' => 2 + (c as u8 - b'a') as usize,
        'é' => 28,
        'è' => 29,
        'ê' => 30,
        'à' => 31,
        'â' => 32,
        'ç' => 33,
        'ù' => 34,
        'û' => 35,
        'î' => 36,
        'ô' => 37,
        'ï' => 38,
        'ë' => 39,
        _ => OTHER,
    }
}

/// Visit the trigram indices of `#word#`.
fn trigrams(word: &[char], mut f: impl FnMut(usize)) {
    let n = word.len();
    let sym = |i: isize| -> usize {
        if i < 0 || i >= n as isize { BOUNDARY } else { symbol(word[i as usize]) }
    };
    for i in -1..=(n as isize - 1) {
        let (a, b, c) = (sym(i), sym(i + 1), sym(i + 2));
        f((a * SYMBOLS + b) * SYMBOLS + c);
    }
}

/// Trains the two models.
pub struct LidBuilder {
    en: Vec<f32>,
    fr: Vec<f32>,
}

impl Default for LidBuilder {
    fn default() -> Self {
        LidBuilder { en: vec![0.0; TRIGRAMS], fr: vec![0.0; TRIGRAMS] }
    }
}

impl LidBuilder {
    /// Add a word with a weight (ln(1 + fpm) works well) to the languages in `lang`.
    pub fn add(&mut self, word: &str, lang: u8, weight: f32) {
        let chars: Vec<char> = word.chars().collect();
        trigrams(&chars, |t| {
            if lang & LANG_EN != 0 {
                self.en[t] += weight;
            }
            if lang & LANG_FR != 0 {
                self.fr[t] += weight;
            }
        });
    }

    fn table(counts: &[f32]) -> Vec<u16> {
        let mut out = vec![0u16; TRIGRAMS];
        for ab in 0..SYMBOLS * SYMBOLS {
            let base = ab * SYMBOLS;
            let ctx: f32 = counts[base..base + SYMBOLS].iter().sum();
            for c in 0..SYMBOLS {
                let p = (counts[base + c] + 0.5) / (ctx + 0.5 * SYMBOLS as f32);
                let v = (-p.ln() * 1000.0).round();
                out[base + c] = v.clamp(0.0, 65535.0) as u16;
            }
        }
        out
    }

    pub fn finish(self) -> Vec<u8> {
        let mut out = Out::default();
        out.magic(LID_MAGIC, LID_VERSION);
        for v in Self::table(&self.en) {
            out.u16(v);
        }
        for v in Self::table(&self.fr) {
            out.u16(v);
        }
        out.0
    }
}

/// The read side.
pub struct CharLid {
    bytes: Bytes,
}

/// Mean log-probability per trigram in each language.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LidScore {
    pub en: f32,
    pub fr: f32,
}

impl LidScore {
    pub fn best(&self) -> f32 {
        self.en.max(self.fr)
    }
}

impl CharLid {
    pub fn open(bytes: Bytes) -> io::Result<CharLid> {
        check_magic(&bytes, LID_MAGIC, LID_VERSION, "lid.bin")?;
        if bytes.len() < 12 + 2 * 2 * TRIGRAMS {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "lid.bin: truncated"));
        }
        Ok(CharLid { bytes })
    }

    pub fn size_bytes(&self) -> usize {
        self.bytes.len()
    }

    /// Score a (lowercase or not) word.
    pub fn score(&self, word: &[char]) -> LidScore {
        let mut en = 0.0f32;
        let mut fr = 0.0f32;
        let mut n = 0;
        trigrams(word, |t| {
            en -= u16_at(&self.bytes, 12 + 2 * t) as f32 / 1000.0;
            fr -= u16_at(&self.bytes, 12 + 2 * (TRIGRAMS + t)) as f32 / 1000.0;
            n += 1;
        });
        let n = n.max(1) as f32;
        LidScore { en: en / n, fr: fr / n }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> CharLid {
        let mut b = LidBuilder::default();
        for (w, f) in [("the", 50000.0), ("that", 9000.0), ("with", 8000.0), ("through", 1500.0), ("thought", 900.0), ("which", 3000.0), ("they", 7000.0), ("there", 4000.0), ("would", 5000.0), ("should", 2000.0)] {
            b.add(w, LANG_EN, (1.0f32 + f).ln());
        }
        for (w, f) in [("les", 40000.0), ("des", 30000.0), ("été", 300.0), ("être", 2000.0), ("très", 1000.0), ("déjà", 500.0), ("français", 400.0), ("école", 100.0), ("après", 800.0), ("même", 1200.0)] {
            b.add(w, LANG_FR, (1.0f32 + f).ln());
        }
        CharLid::open(Bytes::Owned(b.finish())).unwrap()
    }

    #[test]
    fn english_shapes_score_english_and_french_shapes_french() {
        let m = model();
        let cs = |s: &str| s.chars().collect::<Vec<_>>();
        let th = m.score(&cs("thw"));
        assert!(th.en > th.fr, "{th:?}");
        let fr = m.score(&cs("étr"));
        assert!(fr.fr > fr.en, "{fr:?}");
        let junk = m.score(&cs("xqzvkp"));
        assert!(junk.best() < th.best(), "{junk:?} < {th:?}");
    }

    #[test]
    fn the_alphabet_folds_case_and_unknown_characters() {
        assert_eq!(symbol('A'), symbol('a'));
        assert_eq!(symbol('É'), symbol('é'));
        assert_eq!(symbol('7'), OTHER);
        assert_eq!(symbol('-'), OTHER);
    }
}
