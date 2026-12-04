//! The French accent-skeleton index: every accented form is filed under the hash of its
//! unaccented skeleton (école -> ecole), so a typed word with missing or wrong accents finds
//! every dictionary word that differs only by accents. High precision, a few microseconds, and
//! it runs before SymSpell. Pure parts (tested): build + lookup. Doc: docs/ENGINE.md §3.

use smallvec::SmallVec;

use crate::data::{Bytes, HashIndex, HashIndexBuilder};
use crate::lexicon::Lexicon;
use crate::token::{Chars, hash_chars};

#[derive(Default)]
pub struct AccentBuilder {
    inner: HashIndexBuilder,
}

impl AccentBuilder {
    /// Index one lowercase form; forms without accents are skipped (they are their own skeleton).
    pub fn add(&mut self, id: u32, form: &str) {
        let Some(w) = Chars::new(form) else { return };
        let sk = w.skeleton();
        if sk == w {
            return;
        }
        self.inner.insert(hash_chars(sk.as_slice()), id);
    }

    pub fn entries(&self) -> usize {
        self.inner.len()
    }

    pub fn finish(self) -> Vec<u8> {
        self.inner.finish(0.75)
    }
}

pub struct AccentIndex {
    index: HashIndex,
}

impl AccentIndex {
    pub fn open(bytes: Bytes) -> std::io::Result<AccentIndex> {
        Ok(AccentIndex { index: HashIndex::open(bytes, "accent.idx")? })
    }

    pub fn size_bytes(&self) -> usize {
        self.index.size_bytes()
    }

    /// Ids of the accented words whose skeleton equals the skeleton of the lowercase `typed`
    /// (the typed word itself excluded).
    pub fn candidates(&self, lex: &Lexicon, typed: &[char], out: &mut SmallVec<[u32; 8]>) {
        let typed_sk = Chars::from_slice(typed).skeleton();
        self.index.for_each(hash_chars(typed_sk.as_slice()), |id| {
            // (verify: a hash collision or a different word with the same skeleton hash)
            if let Some(form) = Chars::new(lex.form(id))
                && form.skeleton() == typed_sk
                && form.as_slice() != typed
                && !out.contains(&id)
            {
                out.push(id);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::{LANG_FR, LexiconBuilder, Row};

    #[test]
    fn skeletons_find_every_accented_variant() {
        let mut b = LexiconBuilder::default();
        for (w, f) in [("école", 100.0), ("élève", 20.0), ("élevé", 15.0), ("déjà", 500.0), ("chat", 80.0), ("être", 2000.0), ("ça", 900.0)] {
            b.add(&Row { form: w, lang: LANG_FR, fpm: f, flags: 0 });
        }
        let (f, s) = b.finish().unwrap();
        let lx = Lexicon::open(Bytes::Owned(f), Bytes::Owned(s)).unwrap();
        let mut ab = AccentBuilder::default();
        for id in 0..lx.len() as u32 {
            ab.add(id, lx.form(id));
        }
        assert_eq!(ab.entries(), 6);
        let idx = AccentIndex::open(Bytes::Owned(ab.finish())).unwrap();
        let find = |typed: &str| {
            let cs: Vec<char> = typed.chars().collect();
            let mut out: SmallVec<[u32; 8]> = SmallVec::new();
            idx.candidates(&lx, &cs, &mut out);
            let mut v: Vec<&str> = out.iter().map(|id| lx.form(*id)).collect();
            v.sort();
            v
        };
        assert_eq!(find("ecole"), vec!["école"]);
        assert_eq!(find("eleve"), vec!["élevé", "élève"]);
        assert_eq!(find("éleve"), vec!["élevé", "élève"]);
        assert_eq!(find("deja"), vec!["déjà"]);
        assert_eq!(find("ca"), vec!["ça"]);
        assert!(find("chat").is_empty());
        assert!(find("école").is_empty(), "the word itself is not a candidate");
    }
}
