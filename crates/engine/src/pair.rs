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
    // (`tom's`: counted as the name it belongs to; `the's` is no word)
    lx.lookup_str(lower).or_else(|| lower.strip_suffix("'s").filter(|w| w.len() > 2).and_then(|w| lx.lookup_str(w)).filter(|&id| crate::correct::fpm_any(data, id) < 1000.0)).map(|id| Unit { first: id, last: id })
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
    w.len() != 1 || matches!(w[0], 'a' | 'i' | 'y' | 'à' | 'A' | 'I' | 'Y' | 'À')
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

/// What `Engine::shift_odds` weighs, in the order of `Params::ps_weights`.
pub const FEATURES: [&str; 22] = [
    "one", "over_typed", "over_typo", "new", "ln_seen_new", "seen_new", "ln_seen_old", "seen_old", "ln_rarest", "lost", "opening", "name", "capital_inside", "mark", "new_single", "typed_single",
    "length", "late", "short", "doubled", "ln_before_new", "ln_before_old",
];

/// A reading of the typed `a b` as numbers.
pub fn features(r: &crate::ShiftReading, a: &str, b: &str) -> [f32; FEATURES.len()] {
    let upper = |w: &str| w.chars().next().is_some_and(char::is_uppercase);
    let inside = |w: &str| w.chars().skip(1).any(char::is_uppercase);
    let n = |w: &str| w.chars().count();
    let is = |b: bool| b as u8 as f32;
    let opening = upper(a) && r.sentence_start;
    let name = (upper(a) && !r.sentence_start && a != "I") || (upper(b) && b.chars().any(char::is_lowercase));
    [
        1.0,
        (r.new - r.old).clamp(-30.0, 30.0),
        (r.new - r.respelled).clamp(-12.0, 12.0),
        r.new.clamp(-40.0, 0.0),
        (r.seen_new.min(10_000) as f32).ln_1p(),
        is(r.seen_new > 0),
        (r.seen_old.min(1000) as f32).ln_1p(),
        is(r.seen_old > 0),
        r.rarest.max(0.01).ln(),
        (r.unknown - r.fixable) as f32,
        is(opening),
        is(name),
        is(inside(a) || inside(b)),
        is(r.mark),
        is(n(&r.first).min(n(&r.second)) == 1),
        is(n(a).min(n(b)) == 1),
        (n(a) + n(b)).min(16) as f32 / 4.0,
        is(r.shift == Shift::Late),
        is(n(a).max(n(b)) <= 3),
        is(r.doubled),
        (r.before_new.min(1000) as f32).ln_1p(),
        (r.before_old.min(1000) as f32).ln_1p(),
    ]
}

/// How much better `la`, `au`, `sa`, ... fits before `next` than `à`, in ln: `fermer a porte` has
/// lost a letter, not an accent.
pub fn missing_letter(data: &DataSet, next: u32) -> f32 {
    let lm = &data.lm_fr;
    let p = |w: &str| data.lexicon.lookup_str(w).map(|h| (lm.bigram_count(h, next) as f32 + 0.1).ln() - (lm.uni_count(h).max(1) as f32).ln());
    let grave = p("à").unwrap_or(0.0);
    ["la", "au", "ma", "ta", "sa", "as"].iter().filter_map(|w| p(w)).fold(f32::NEG_INFINITY, f32::max) - grave
}

/// What tells `à` from `a`, in the order of `Params::ag_weights`.
pub const GRAVE_FEATURES: [&str; 32] = [
    "one", "left", "left_sure", "right", "right_sure", "verbs", "no_verb", "verb_before", "noun_before", "subject_alone", "noun_subject", "pronoun_before", "y_before", "infinitive_after", "participle_after", "noun_after", "determiner_after", "name_after", "name_before",
    "takes_a", "asks", "relative", "pronoun_verb", "first_word", "no_verb_infinitive", "verb_participle",
    "and_before", "antecedent", "relative_verb_before", "long", "noun_subject_right", "verbs_infinitive",
];

/// How much of a French word's use follows one of `heads`, 0 to 1.
fn follows(data: &DataSet, w: u32, heads: &[&str]) -> f32 {
    let lm = &data.lm_fr;
    let n: u32 = heads.iter().filter_map(|h| data.lexicon.lookup_str(h)).map(|h| lm.bigram_count(h, w)).sum();
    n as f32 / (lm.uni_count(w) as f32 + 50.0)
}

const SUBJECTS: [&str; 10] = ["je", "j'", "tu", "il", "elle", "on", "nous", "vous", "ils", "elles"];
const DETERMINERS: [&str; 30] =
    ["chaque", "aucun", "aucune", "quelque", "toute", "au", "le", "la", "l'", "les", "un", "une", "des", "ce", "cet", "cette", "ces", "mon", "ma", "mes", "ton", "ta", "son", "sa", "ses", "notre", "votre", "leur", "leurs", "du"];
const BEFORE_INFINITIVE: [&str; 10] = ["pour", "de", "d'", "sans", "peut", "veux", "faut", "va", "peux", "faire"];
const BEFORE_PARTICIPLE: [&str; 12] = ["ont", "ai", "avait", "avons", "avez", "as", "est", "sont", "été", "avoir", "avaient", "être"];

/// `typed` is the past participle its auxiliary was waiting for, and `new` is none: `tu as bu ta`
/// is not "as but a".
pub fn breaks_participle(data: &DataSet, before: &str, typed: &str, new: &str) -> bool {
    let last = before.split_whitespace().next_back().unwrap_or("").to_lowercase();
    let last = lang::elided_tail(&last).unwrap_or(&last);
    if last != "a" && !BEFORE_PARTICIPLE.contains(&last) {
        return false;
    }
    let share = |w: &str| data.lexicon.lookup_str(w).map_or(0.0, |id| follows(data, id, &BEFORE_PARTICIPLE));
    let (t, n) = (share(typed), share(new));
    t >= 0.1 && t > 2.0 * n
}

/// The clause up to `a` / `à` (its words in lower case, elisions apart) and the word after, as
/// numbers: which of the two is a verb missing, and which a second one too many.
pub fn grave_features(data: &DataSet, clause: &[&str], capital_before: bool, next: &str, capital_after: bool) -> [f32; GRAVE_FEATURES.len()] {
    let lx = &data.lexicon;
    let is = |b: bool| b as u8 as f32;
    let id = |w: &str| lx.lookup_str(w);
    let prev = clause.last().copied().unwrap_or("");
    let next_unit = unit(data, next).map(|u| u.first);
    let e = a_grave(data, id(prev), next_unit).unwrap_or_default();
    let sure = |x: f32, n: u32| x * n as f32 / (n as f32 + 30.0);
    // a conjugated verb: what follows je, tu, il, ... (or `qui`, `ne`, `se`), and no noun
    let verbness = |i: usize| {
        let w = clause[i];
        // (`arrives-tu à le`, `donne-le à`)
        if i + 1 < clause.len() && clause[i + 1].starts_with('-') {
            return 1.0;
        }
        if w.starts_with('-') || SUBJECTS.contains(&w) || DETERMINERS.contains(&w) || matches!(w, "ne" | "n'" | "se" | "s'" | "me" | "m'" | "te" | "t'" | "y" | "en" | "lui" | "pas" | "plus" | "et" | "ou" | "que" | "qui" | "qu'" | "d'" | "c'" | "ça" | "avec" | "de") {
            return 0.0;
        }
        if matches!(w, "est" | "sont" | "était" | "étaient" | "ai" | "as" | "ont" | "avait" | "suis" | "es" | "sommes" | "êtes" | "avez" | "avons" | "va" | "vais" | "vas" | "vont" | "fait" | "a") {
            return 1.0;
        }
        let Some(x) = id(w) else { return 0.0 };
        let v = follows(data, x, &SUBJECTS) + follows(data, x, &["ne", "n'", "se", "s'", "qui", "me", "m'", "te", "t'"]);
        // (right after a determiner it is a noun: `la porte a`)
        if i > 0 && DETERMINERS.contains(&clause[i - 1]) && !(clause[i - 1].starts_with('l') && i > 1 && SUBJECTS.contains(&clause[i - 2])) { v.min(0.1) } else { (v * 3.0).min(1.0) }
    };
    let verbs: f32 = (0..clause.len()).map(verbness).sum();
    let opens = clause.iter().filter(|w| matches!(**w, "que" | "qu'" | "qui" | "dont" | "où" | "si" | "comment" | "quand" | "lorsque" | "parce" | "puisque" | "comme" | "pourquoi")).count() as f32;
    let free = (verbs - opens).clamp(-1.0, 2.0);
    let no_verb = is(verbs < 0.3);
    let noun = |w: Option<u32>| w.map_or(0.0, |w| (follows(data, w, &DETERMINERS) * 1.5).min(1.0));
    let n = clause.len();
    let after_det = n >= 2 && DETERMINERS.contains(&clause[n - 2]);
    // what a verb earlier in the clause asks for: `donne ça à`, `aidé Tom à`
    let takes = (0..n.saturating_sub(1)).rev().take(4).filter_map(|i| id(clause[i]).filter(|_| verbness(i) > 0.3 || clause[i].ends_with(['é', 'r']))).filter_map(|w| a_grave(data, Some(w), None)).map(|g| sure(g.left, g.seen_left)).fold(0.0f32, f32::max);
    let infinitive = next_unit.map_or(0.0, |w| (follows(data, w, &BEFORE_INFINITIVE) * 2.0).min(1.0));
    let participle = next_unit.map_or(0.0, |w| (follows(data, w, &BEFORE_PARTICIPLE) * 2.0).min(1.0));
    let pronoun = matches!(prev, "il" | "elle" | "on" | "qui" | "ça" | "cela" | "lui" | "personne" | "rien" | "tout" | "quelqu'un" | "chacun" | "celui-ci" | "ceci");
    let name_before = capital_before && n > 0;
    [
        1.0,
        e.left.clamp(-8.0, 8.0),
        sure(e.left, e.seen_left).clamp(-8.0, 8.0),
        e.right.clamp(-8.0, 8.0),
        sure(e.right, e.seen_right).clamp(-8.0, 8.0),
        free,
        no_verb,
        if n > 0 { verbness(n - 1) } else { 0.0 },
        noun(id(prev)),
        is(n <= 3) * no_verb,
        is(after_det) * no_verb,
        is(pronoun),
        is(prev == "y"),
        infinitive,
        participle,
        noun(next_unit),
        is(DETERMINERS.contains(&next) || next.starts_with("l'")),
        is(capital_after),
        is(name_before),
        takes.min(6.0),
        is(clause.iter().any(|w| matches!(*w, "quel" | "quelle" | "quels" | "quelles" | "combien"))),
        is(opens > 0.0),
        is(n >= 2 && SUBJECTS.contains(&clause[n - 2])),
        is(n == 0),
        no_verb * infinitive,
        (1.0 - no_verb) * participle,
        is(matches!(prev, "et" | "mais" | "ou" | "puis" | "donc" | "car")),
        // `ce que tu fais a du sens`, `celui qui aime a un ...`: the verb around the relative
        is(clause.windows(2).any(|w| matches!(w[0], "ce" | "celui" | "celle" | "ceux" | "celles" | "tout" | "ça") && matches!(w[1], "que" | "qu'" | "qui" | "dont"))),
        is(opens > 0.0) * if n > 0 { verbness(n - 1) } else { 0.0 },
        is(n > 10),
        is(after_det) * e.right.clamp(-8.0, 8.0),
        free * infinitive,
    ]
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
