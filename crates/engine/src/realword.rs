//! Real-word slips: a known word that is one slip from another known word the context wants
//! far more (`thee food` -> the, `btu it` -> but, `you car` -> your, `abut the` -> about).
//!
//! Only English, only lower case, only once the next word is known (read-ahead): the typed
//! word and each one-slip neighbour are weighed by both pairs they make, with the word before
//! and the word after, plus the odds of the slip itself:
//!
//! `llr = [ln P(c | prev) + ln P(next | c)] − [ln P(w | prev) + ln P(next | w)] − slip cost`
//!
//! The neighbour is taken when `llr` clears a margin, it is attested with the next word (and
//! with the previous word, when that one is known), and no other neighbour comes close.
//! Pure function of the data: tested in tests/realword.rs and by `sent-eval --suite web`.

use crate::correct::{self, lm_logp};
use crate::dataset::DataSet;
use crate::keyboard::{KeyboardModel, Relation};
use crate::lang::Before;
use crate::lexicon::{FLAG_CASED, LANG_EN};
use crate::lm::SENT_START;
use crate::params::Params;

/// The kind of slip that turns the intended word into the typed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slip {
    /// Two letters swapped (`btu`).
    Swap,
    /// A neighbouring key (`ling` for long).
    Key,
    /// A letter left out (`you` for your).
    Drop,
    /// A letter too many (`thee` for the).
    Extra,
    /// Words people mix up by sound, not by slip (`then` for than).
    Confusion,
}

/// Pairs mixed up by sound (both ways), on top of the one-slip neighbours.
const CONFUSED: &[(&str, &str)] = &[("then", "than"), ("affect", "effect"), ("affected", "effected"), ("accept", "except"), ("advice", "advise"), ("lose", "loose"), ("quite", "quiet"), ("breath", "breathe"), ("chose", "choose"), ("lead", "led"), ("past", "passed"), ("weather", "whether"), ("council", "counsel"), ("principal", "principle"), ("desert", "dessert"), ("cite", "site"), ("sight", "site"), ("peace", "piece"), ("brake", "break"), ("hear", "here"), ("whose", "who's"), ("its", "it's"), ("your", "you're"), ("their", "they're"), ("there", "their"), ("there", "they're"), ("to", "too"), ("two", "too"), ("no", "know"), ("new", "knew"), ("right", "write"), ("buy", "by"), ("week", "weak"), ("wear", "where"), ("aloud", "allowed")];

/// The best neighbour: its id, the slip, the log-likelihood ratio over the typed word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub id: u32,
    pub slip: Slip,
    pub llr: f32,
}

fn slip_cost(p: &Params, s: Slip) -> f32 {
    p.rw_base
        + match s {
            Slip::Swap => p.rw_cost_swap,
            Slip::Key => p.rw_cost_key,
            Slip::Drop => p.rw_cost_drop,
            Slip::Extra => p.rw_cost_extra,
            Slip::Confusion => p.rw_cost_confusion,
        }
}

/// Every word one slip from `w` (ASCII lower-case letters), with its slip, and the words it is
/// mixed up with by sound.
pub fn neighbours(w: &[char], kb: &KeyboardModel, mut f: impl FnMut(&str, Slip)) {
    let ws: String = w.iter().collect();
    for &(a, b) in CONFUSED {
        if a == ws {
            f(b, Slip::Confusion);
        } else if b == ws {
            f(a, Slip::Confusion);
        }
    }
    let n = w.len();
    let mut buf: Vec<char> = Vec::with_capacity(n + 1);
    let emit = |buf: &Vec<char>, s: Slip, f: &mut dyn FnMut(&str, Slip)| {
        let st: String = buf.iter().collect();
        f(&st, s);
    };
    for i in 0..n.saturating_sub(1) {
        if w[i] != w[i + 1] {
            buf.clear();
            buf.extend_from_slice(w);
            buf.swap(i, i + 1);
            emit(&buf, Slip::Swap, &mut f);
        }
    }
    for i in 0..n {
        for c in 'a'..='z' {
            if c != w[i] && matches!(kb.relation(w[i], c), Relation::Adjacent | Relation::Diagonal) {
                buf.clear();
                buf.extend_from_slice(w);
                buf[i] = c;
                emit(&buf, Slip::Key, &mut f);
            }
        }
    }
    // the typed word has a letter too many: the intended word lacks it
    if n >= 2 {
        for i in 0..n {
            if i > 0 && w[i] == w[i - 1] {
                continue; // (one doubled letter makes one candidate)
            }
            buf.clear();
            buf.extend_from_slice(&w[..i]);
            buf.extend_from_slice(&w[i + 1..]);
            emit(&buf, Slip::Extra, &mut f);
        }
    }
    // the typed word lacks a letter: the intended word has one more
    for i in 0..=n {
        for c in 'a'..='z' {
            if i > 0 && w[i - 1] == c {
                continue; // (a doubled letter once)
            }
            buf.clear();
            buf.extend_from_slice(&w[..i]);
            buf.push(c);
            buf.extend_from_slice(&w[i..]);
            emit(&buf, Slip::Drop, &mut f);
        }
    }
}

/// Two forms of one word by a regular ending (`innocent` / innocents, `use` / used, `try` /
/// tries), not two words that merely share letters (`the` / thee, `ten` / tend).
pub fn inflection(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.len() < 3 {
        return false;
    }
    let stems = [Some(short), short.strip_suffix('e'), short.strip_suffix('y')];
    stems.into_iter().flatten().any(|stem| {
        long.strip_prefix(stem).is_some_and(|end| {
            matches!(end, "s" | "es" | "ed" | "ing" | "ly" | "'s" | "er" | "ers")
                || (end == "d" && short.ends_with('e'))
                || (short.ends_with('y') && matches!(end, "ies" | "ied" | "ily"))
        })
    })
}

/// The context score of `id` between the previous word and the next: the two pair log
/// probabilities.
fn fit(data: &DataSet, p: &Params, id: u32, prev: Option<u32>, next: u32, p_fr: f32) -> f32 {
    lm_logp(data, p, id, prev, p_fr) + lm_logp(data, p, next, Some(id), p_fr)
}

/// ln P(c | prev) P(next | c) up to a constant, from the raw pair counts (0.5 added to each):
/// unsmoothed, so a pair never seen counts against its word (`the her` against `take her`).
pub fn pair_fit(data: &DataSet, p_fr: f32, id: u32, prev: Option<u32>, next: u32) -> f32 {
    let lm = if p_fr < 0.5 { &data.lm_en } else { &data.lm_fr };
    let right = (lm.bigram_count(id, next) as f32 + 0.5).ln();
    match prev {
        Some(w) => (lm.bigram_count(w, id) as f32 + 0.5).ln() + right - (lm.uni_count(id) as f32 + 1.0).ln(),
        None => right,
    }
}

/// The neighbour the context wants instead of the known word `id` (typed `w`), if any: the
/// best of `scan`, clear of the threshold and of the runner-up.
pub fn check(data: &DataSet, p: &Params, kb: &KeyboardModel, id: u32, w: &[char], before: &Before) -> Option<Found> {
    let all = scan(data, p, kb, id, w, before);
    let b = *all.first()?;
    let second = all.get(1).map_or(f32::NEG_INFINITY, |s| s.llr);
    (b.llr >= p.rw_margin && b.llr - second >= p.rw_lead).then_some(b)
}

/// Every neighbour of the known word `id` (typed `w`) with evidence on both sides, best first
/// (by `llr`, which may be negative: the second look weighs them with the whole sentence).
pub fn scan(data: &DataSet, p: &Params, kb: &KeyboardModel, id: u32, w: &[char], before: &Before) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    if !p.rw_on || before.p_fr >= p.rw_max_p_fr || w.len() < 2 || w.len() > 12 || !w.iter().all(|c| c.is_ascii_lowercase() || *c == '\'') {
        return out;
    }
    let Some(next) = before.next1_id else { return out };
    let prev = if before.sentence_start { Some(SENT_START) } else { before.prev1_id };
    if p.rw_need_prev && prev.is_none() {
        return out;
    }
    let long = if w.len() >= p.rw_long_from as usize { p.rw_cost_long } else { 0.0 };
    let lm = &data.lm_en;
    let w_fpm = correct::fpm_in(data, id, LANG_EN);
    let w_fit = fit(data, p, id, prev, next, before.p_fr);
    let w_next = lm.bigram_count(id, next);
    let w_prev = prev.map(|pv| lm.bigram_count(pv, id)).unwrap_or(0);
    // (a typed word the context already likes on both sides is never in doubt)
    if w_next as f32 >= p.rw_typed_pair_max && w_prev as f32 >= p.rw_typed_pair_max {
        return out;
    }
    // (nor one that pairs often with either neighbour: `with them`, `inn was`)
    let side_max = w_next.max(w_prev) as f32;
    let typed: String = w.iter().collect();
    neighbours(w, kb, |s, slip| {
        let Some(c) = data.lexicon.lookup_str(s) else { return };
        if c == id || data.lexicon.flags(c) & FLAG_CASED != 0 || out.iter().any(|f| f.id == c) {
            return;
        }
        if slip != Slip::Confusion && side_max >= p.rw_typed_side_max {
            return;
        }
        let c_fpm = correct::fpm_in(data, c, LANG_EN);
        if c_fpm < p.rw_min_fpm || c_fpm < p.rw_min_ratio * w_fpm {
            return;
        }
        // evidence on both sides for the neighbour
        if (lm.bigram_count(c, next) as f32) < p.rw_min_pair {
            return;
        }
        if let Some(pv) = prev
            && (lm.bigram_count(pv, c) as f32) < p.rw_min_pair
        {
            return;
        }
        let first = s.chars().next() != w.first().copied();
        // (a letter added in front is the rarest slip of all: `sand` is not `and`)
        let first = first || (slip == Slip::Extra && w.len() == s.chars().count() + 1 && w[1..].iter().copied().eq(s.chars()));
        let first_cost = if slip == Slip::Extra && first && w[1..].iter().copied().eq(s.chars()) { p.rw_cost_first + p.rw_cost_front } else if first { p.rw_cost_first } else { 0.0 };
        let form = inflection(s, &typed);
        let llr = fit(data, p, c, prev, next, before.p_fr) - w_fit - slip_cost(p, slip) - first_cost - if form { p.rw_cost_form } else { 0.0 } - long;
        out.push(Found { id: c, slip, llr });
    });
    out.sort_by(|a, b| b.llr.total_cmp(&a.llr));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_of_one_word_by_a_regular_ending() {
        for (a, b) in [("innocent", "innocents"), ("use", "used"), ("try", "tries"), ("taste", "tastes"), ("possible", "possibles"), ("look", "looking")] {
            assert!(inflection(a, b) && inflection(b, a), "{a} {b}");
        }
        for (a, b) in [("the", "thee"), ("ten", "tend"), ("in", "inn"), ("form", "from"), ("then", "than")] {
            assert!(!inflection(a, b), "{a} {b}");
        }
    }
}
