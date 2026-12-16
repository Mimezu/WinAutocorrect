//! Two words decided together, once the second one is typed:
//!
//! - **A space one letter off** (`un epomme` -> une pomme, `unep omme` -> une pomme, `th ecat`
//!   -> the cat, `i nthe` -> in the): the space bar hit one key too early or too late. Every
//!   letter is right, so moving the space gives two words back exactly.
//! - **`a` / `à` in French** (`c'est a voir` -> à voir, `il à mangé` -> a mangé): the verb and
//!   the preposition, told apart by the word before and the word after.
//!
//! Both weigh the two readings with the word pairs of both languages:
//!
//! `gain = ln P(new first | before) P(new second | new first) − ln P(as typed)`
//!
//! where a typed word the dictionary does not know counts as what the engine would make of it
//! alone, at the cost of a typo. The change is made only when the gain clears a margin that
//! depends on how the pair was typed: two real words need far more than a pair with a word that
//! does not exist. Pure functions of the data, tested in tests/pairs.rs, measured by
//! `slip-bench` (docs/ENGINE.md §3.6).

use crate::correct::lm_logp;
use crate::dataset::DataSet;
use crate::lang;
use crate::lexicon::{LANG_EN, LANG_FR};
use crate::params::Params;

/// Which way the space went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    /// The space came one letter early: `un epomme`.
    Early,
    /// One letter late: `unep omme`.
    Late,
}

/// A word as the word pairs count it: one lexicon word, or a French elision and its word
/// (`l'école` is `l'` then `école`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub first: u32,
    pub last: u32,
}

/// `lower` (lower case, straight apostrophes) as a unit, if the dictionary knows it.
pub fn unit(data: &DataSet, lower: &str) -> Option<Unit> {
    let lx = &data.lexicon;
    if let Some(tail) = lang::elided_tail(lower) {
        let head = &lower[..lower.len() - tail.len()];
        if let (Some(h), Some(t)) = (lx.lookup_str(head), lx.lookup_str(tail)) {
            return Some(Unit { first: h, last: t });
        }
    }
    lx.lookup_str(lower).map(|id| Unit { first: id, last: id })
}

/// ln P of `u` after `prev`.
pub fn unit_logp(data: &DataSet, p: &Params, u: Unit, prev: Option<u32>, p_fr: f32) -> f32 {
    let a = lm_logp(data, p, u.first, prev, p_fr);
    if u.first == u.last { a } else { a + lm_logp(data, p, u.last, Some(u.first), p_fr) }
}

/// How often the corpora saw `b` right after `a`, both languages.
pub fn seen(data: &DataSet, a: Unit, b: Unit) -> u32 {
    data.lm_en.bigram_count(a.last, b.first) + data.lm_fr.bigram_count(a.last, b.first)
}

/// A word of one letter that stands alone: a, i, y, à, ô (`o` only as in `o clock`, never).
fn stands_alone(w: &[char]) -> bool {
    w.len() != 1 || matches!(w[0], 'a' | 'i' | 'y' | 'à')
}

/// The two ways to move the space of `a b` by one letter: the new words, when both can be words.
pub fn shifts(a: &[char], b: &[char]) -> impl Iterator<Item = (Shift, Vec<char>, Vec<char>)> {
    let early = (b.len() >= 2).then(|| {
        let mut x = a.to_vec();
        x.push(b[0]);
        (Shift::Early, x, b[1..].to_vec())
    });
    let late = (a.len() >= 2).then(|| {
        let mut y = vec![a[a.len() - 1]];
        y.extend_from_slice(b);
        (Shift::Late, a[..a.len() - 1].to_vec(), y)
    });
    let edge = |w: &[char]| w.first().is_some_and(|c| c.is_alphabetic()) && w.last().is_some_and(|c| c.is_alphabetic());
    early.into_iter().chain(late).filter(move |(_, x, y)| edge(x) && edge(y) && stands_alone(x) && stands_alone(y))
}

/// What the word pairs say of `à` against `a` between two words, in French.
#[derive(Clone, Copy, Debug, Default)]
pub struct AGrave {
    /// ln of count(prev à) / count(prev a), half a sighting added to each, less what the two
    /// words' own frequencies give; 0 without a word before.
    pub left: f32,
    /// The same with the word after.
    pub right: f32,
    /// Times the corpora saw either of them there.
    pub seen_left: u32,
    pub seen_right: u32,
}

impl AGrave {
    /// ln odds of `à` (negative: `a`), the two words being as frequent as each other.
    pub fn odds(&self) -> f32 {
        self.left + self.right
    }
}

/// The evidence for `à` or `a` after `prev` and before `next`.
pub fn a_grave(data: &DataSet, prev: Option<u32>, next: Option<u32>) -> Option<AGrave> {
    let lx = &data.lexicon;
    let (a, g) = (lx.lookup_str("a")?, lx.lookup_str("à")?);
    let lm = &data.lm_fr;
    let ln = |c: u32| (c as f32 + 0.5).ln();
    let base = (lm.uni_count(g).max(1) as f32).ln() - (lm.uni_count(a).max(1) as f32).ln();
    let mut out = AGrave::default();
    if let Some(w) = prev {
        let (ca, cg) = (lm.bigram_count(w, a), lm.bigram_count(w, g));
        out.seen_left = ca + cg;
        out.left = ln(cg) - ln(ca) - base;
    }
    if let Some(w) = next {
        let (ca, cg) = (lm.bigram_count(a, w), lm.bigram_count(g, w));
        out.seen_right = ca + cg;
        out.right = ln(cg) - ln(ca) - base;
    }
    Some(out)
}

/// Frequency of the rarer half of a unit, in the language that knows it best.
pub fn rarest_fpm(data: &DataSet, u: Unit) -> f32 {
    let f = |id: u32| crate::correct::fpm_in(data, id, LANG_EN).max(crate::correct::fpm_in(data, id, LANG_FR));
    f(u.first).min(f(u.last))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(a: &str, b: &str) -> Vec<(Shift, String, String)> {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        shifts(&a, &b).map(|(k, x, y)| (k, x.iter().collect(), y.iter().collect())).collect()
    }

    #[test]
    fn the_space_moves_one_letter_each_way() {
        assert_eq!(s("un", "epomme"), vec![(Shift::Early, "une".into(), "pomme".into()), (Shift::Late, "u".into(), "nepomme".into())].into_iter().filter(|x: &(Shift, String, String)| x.1 != "u").collect::<Vec<_>>());
        assert!(s("unep", "omme").contains(&(Shift::Late, "une".into(), "pomme".into())));
        assert!(s("i", "nthe").contains(&(Shift::Early, "in".into(), "the".into())));
        // (a lone consonant is no word, and a word neither starts nor ends with an apostrophe)
        assert!(s("th", "ex").iter().all(|x| x.2 != "x"));
        assert!(s("j", "'ai").is_empty());
    }
}
