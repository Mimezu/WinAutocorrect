//! Suggestions while typing (SPEC §7): the end of the word being typed, or the next word
//! after a space. Candidates come from the lexicon (every word with the typed prefix, or the
//! 3 000 most frequent words for a next word), scored by the bigram model with the previous
//! word, and from the user's own phrases (`phrases.rs`), the app's table weighing most. The
//! mixture is P = a·P_app + g·P_global + (1 − a − g)·P_lm, where a and g grow with how much the
//! user has typed in that context. A suggestion shows only when the best one is likely enough
//! (`Params::suggest_*`). Nothing here changes a correction.
//! Learning (`learn_phrases`): runs of known words from finished text; an unknown word, a
//! number or punctuation ends a run.
//! Pure parts (tested): all of it. Doc: docs/ENGINE.md §9.

use std::collections::HashMap;

use crate::caps;
use crate::correct::lm_logp;
use crate::keyboard::Layout;
use crate::lang;
use crate::lexicon::{FLAG_ABBR, FLAG_NOSUGGEST, FLAG_PROPER};
use crate::phrases::{GLOBAL, START};
use crate::token::lower;
use crate::Engine;

/// One suggestion.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    /// The whole word as it would read, casing applied ("Production" for "Prod").
    pub word: String,
    pub p: f32,
    /// The user's own phrases weigh in it.
    pub personal: bool,
}

/// Lexicon words read for one completion, at most.
const MAX_SCAN: usize = 40_000;
/// The next-word pool: the most frequent words.
const POOL: usize = 3_000;
/// Candidates kept from the lexicon side.
const KEEP: usize = 40;

/// Strip punctuation around a token (letters, digits and inner apostrophes and hyphens stay).
fn core(tok: &str) -> &str {
    tok.trim_matches(|c: char| !c.is_alphanumeric())
}

fn is_sentence_end(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…')
}

fn lc(s: &str) -> String {
    s.chars().map(lower).collect()
}

/// A word the phrase tables may hold: letters (an apostrophe or hyphen inside), not too long.
fn wordlike(s: &str) -> bool {
    let n = s.chars().count();
    (1..=30).contains(&n) && s.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '’' || c == '-') && s.chars().next().is_some_and(|c| c.is_alphabetic())
}

/// The context words before the caret: (the word before the last, the last word), lowercase;
/// `START` stands for a sentence start. None where punctuation or an odd token breaks the run.
pub fn context_words(before: &str) -> (Option<String>, Option<String>) {
    let mut start = before.len().saturating_sub(200);
    while !before.is_char_boundary(start) {
        start += 1;
    }
    let tail = &before[start..];
    if tail.trim().is_empty() {
        return (None, Some(START.to_string()));
    }
    if !tail.ends_with([' ', '\t', '\n', '\r']) {
        // (the word is glued to something: a bracket, a quote)
        return (None, None);
    }
    let trimmed = tail.trim_end_matches([' ', '\t']);
    if trimmed.ends_with(['\n', '\r']) {
        return (None, Some(START.to_string()));
    }
    let toks: Vec<&str> = trimmed.split_whitespace().collect();
    let Some(&last) = toks.last() else { return (None, Some(START.to_string())) };
    let end = last.chars().next_back().unwrap_or(' ');
    if is_sentence_end(end) {
        return (None, Some(START.to_string()));
    }
    if !end.is_alphanumeric() {
        return (None, None);
    }
    let w2 = lc(core(last));
    if !wordlike(&w2) {
        return (None, None);
    }
    let w1 = match toks.len().checked_sub(2).map(|i| toks[i]) {
        None => (start == 0).then(|| START.to_string()),
        Some(t) => {
            let e = t.chars().next_back().unwrap_or(' ');
            let opened = last.starts_with(|c: char| !c.is_alphanumeric());
            if opened {
                None
            } else if is_sentence_end(e) {
                Some(START.to_string())
            } else if e.is_alphanumeric() && wordlike(core(t)) {
                Some(lc(core(t)))
            } else {
                None
            }
        }
    };
    (w1, Some(w2))
}

#[derive(Clone, Copy, Debug, Default)]
struct Cand {
    id: Option<u32>,
    lm: f32,
    app: f32,
    glob: f32,
}

impl Engine {
    /// The most frequent suggestible words, for next-word candidates (computed once).
    fn pool(&self) -> &[u32] {
        self.pool.get_or_init(|| {
            let lex = &self.data.lexicon;
            let mut ids: Vec<(f32, u32)> = (0..lex.len() as u32)
                .filter(|&id| lex.flags(id) & (FLAG_NOSUGGEST | FLAG_ABBR | FLAG_PROPER) == 0 && wordlike(lex.form(id)))
                .map(|id| (lex.fpm(id), id))
                .collect();
            if ids.len() > POOL {
                ids.select_nth_unstable_by(POOL, |a, b| b.0.total_cmp(&a.0));
                ids.truncate(POOL);
            }
            ids.into_iter().map(|(_, id)| id).collect()
        })
    }

    /// Up to `max` suggestions for the caret after `before` with `prefix` typed of the current
    /// word (empty: the next word). Empty when nothing is likely enough.
    pub fn suggest(&self, before: &str, prefix: &str, app: Option<&str>, p_fr_prior: Option<f32>, layout: Layout, max: usize) -> Vec<Suggestion> {
        let p = &self.params;
        let lex = &self.data.lexicon;
        let n_pre = prefix.chars().count();
        if n_pre > 0 && (n_pre < p.suggest_min_prefix || !wordlike(prefix)) {
            return vec![];
        }
        let prior = p_fr_prior.unwrap_or(match layout {
            Layout::Azerty => p.lang_prior_azerty,
            _ => p.lang_prior_us,
        });
        let b = lang::analyse(before, lex, p, prior, &self.abbreviations);
        if b.in_code {
            return vec![];
        }
        let pre = lc(prefix);
        let capital_typed = prefix.chars().next().is_some_and(|c| c.is_uppercase());
        let mut cands: HashMap<String, Cand> = HashMap::new();

        // the lexicon and the bigram model
        let mut lm_total = 0f32;
        let mut top: Vec<(f32, u32)> = Vec::with_capacity(KEEP + 1);
        let keep = |lp: f32, id: u32, top: &mut Vec<(f32, u32)>| {
            if top.len() < KEEP {
                top.push((lp, id));
            } else if let Some(i) = top.iter().enumerate().min_by(|a, b| a.1.0.total_cmp(&b.1.0)).map(|(i, _)| i)
                && top[i].0 < lp
            {
                top[i] = (lp, id);
            }
        };
        if n_pre > 0 {
            use fst::Streamer;
            let mut s = lex.prefix_stream(&pre);
            let mut n = 0;
            while let Some((form, id)) = s.next() {
                n += 1;
                if n > MAX_SCAN {
                    break;
                }
                let id = id as u32;
                let fl = lex.flags(id);
                if fl & (FLAG_NOSUGGEST | FLAG_ABBR) != 0 || (fl & FLAG_PROPER != 0 && !capital_typed) {
                    continue;
                }
                let lp = lm_logp(&self.data, p, id, b.prev1_id, b.p_fr);
                lm_total += lp.exp();
                if std::str::from_utf8(form).is_ok_and(|f| f.chars().count() >= n_pre + p.suggest_min_added) {
                    keep(lp, id, &mut top);
                }
            }
        } else {
            for &id in self.pool() {
                let lp = lm_logp(&self.data, p, id, b.prev1_id, b.p_fr);
                keep(lp, id, &mut top);
            }
        }
        let lm_p = |lp: f32| if n_pre > 0 { if lm_total > 0.0 { lp.exp() / lm_total } else { 0.0 } } else { lp.exp() };
        for (lp, id) in top {
            cands.insert(lex.form(id).to_string(), Cand { id: Some(id), lm: lm_p(lp), ..Default::default() });
        }

        // the user's phrases: the trigram context when it has followers, else the bigram one
        let (w1, w2) = context_words(before);
        let tri = w1.as_ref().zip(w2.as_ref()).map(|(a, b)| format!("{a} {b}"));
        let mut personal = |table: &str| -> f32 {
            let pick = |ctx: Option<&String>| -> Vec<(String, f32)> {
                let Some(ctx) = ctx else { return vec![] };
                self.phrases.followers(table, ctx).iter().filter(|(w, _)| w.starts_with(&pre) && w.chars().count() >= n_pre + if n_pre > 0 { p.suggest_min_added } else { 1 }).cloned().collect()
            };
            let mut f = pick(tri.as_ref());
            if f.iter().map(|x| x.1).sum::<f32>() < 2.0 {
                let bi = pick(w2.as_ref());
                if bi.iter().map(|x| x.1).sum::<f32>() > f.iter().map(|x| x.1).sum::<f32>() {
                    f = bi;
                }
            }
            let n: f32 = f.iter().map(|x| x.1).sum();
            for (w, c) in f {
                let e = cands.entry(w.clone()).or_insert_with(|| {
                    let id = lex.lookup_str(&w);
                    let lm = id.map(|id| lm_p(lm_logp(&self.data, p, id, b.prev1_id, b.p_fr))).unwrap_or(0.0);
                    Cand { id, lm, ..Default::default() }
                });
                let share = c / (n + 0.5);
                if table == GLOBAL {
                    e.glob = share;
                } else {
                    e.app = share;
                }
            }
            n
        };
        let n_app = app.filter(|a| !a.is_empty()).map(&mut personal).unwrap_or(0.0);
        let n_glob = personal(GLOBAL);
        let a = 0.75 * n_app / (n_app + 2.0);
        let g = (1.0 - a) * 0.7 * n_glob / (n_glob + 2.0);
        let l = 1.0 - a - g;

        let mut out: Vec<Suggestion> = cands
            .into_iter()
            .filter(|(w, _)| *w != pre)
            .map(|(w, c)| {
                let word = self.cased(&w, c.id, prefix, b.sentence_start && !b.after_colon);
                Suggestion { word, p: a * c.app + g * c.glob + l * c.lm, personal: c.app > 0.0 || c.glob > 0.0 }
            })
            .collect();
        out.sort_by(|x, y| y.p.total_cmp(&x.p).then_with(|| x.word.cmp(&y.word)));
        let min = if n_pre > 0 { p.suggest_min_p } else { p.suggest_next_min_p };
        if out.first().is_none_or(|s| s.p < min) {
            return vec![];
        }
        out.retain(|s| s.p >= p.suggest_alt_min_p);
        // (two candidates that read the same once cased: the first stays)
        let mut seen = std::collections::HashSet::new();
        out.retain(|s| seen.insert(s.word.clone()));
        out.truncate(max);
        out
    }

    /// The running P(French) of the text before the caret (the engine's estimate).
    pub fn p_french(&self, before: &str, p_fr_prior: Option<f32>, layout: Layout) -> f32 {
        let p = &self.params;
        let prior = p_fr_prior.unwrap_or(match layout {
            Layout::Azerty => p.lang_prior_azerty,
            _ => p.lang_prior_us,
        });
        lang::analyse(before, &self.data.lexicon, p, prior, &self.abbreviations).p_fr
    }

    /// The word as it would be typed here: the dictionary casing (Paris), the typed prefix's
    /// casing (PROD -> PRODUCTION, Prod -> Production), a sentence capital.
    fn cased(&self, lower_word: &str, id: Option<u32>, prefix: &str, sentence_start: bool) -> String {
        let base = id.and_then(|id| self.data.lexicon.cased_form(id)).unwrap_or(lower_word).to_string();
        let n = prefix.chars().count();
        let letters: Vec<char> = prefix.chars().filter(|c| c.is_alphabetic()).collect();
        if letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()) {
            return base.to_uppercase();
        }
        let capital = if n > 0 { prefix.chars().next().is_some_and(|c| c.is_uppercase()) } else { sentence_start };
        if capital && base.chars().next().is_some_and(|c| c.is_lowercase()) {
            return caps::capitalise(&base.chars().collect::<Vec<_>>());
        }
        base
    }

    /// Learn the runs of known words in a piece of finished text. `sentence_start`: the text
    /// starts a sentence (a field start, or after . ! ?).
    pub fn learn_phrases(&mut self, text: &str, sentence_start: bool, app: Option<&str>) {
        let mut run: Vec<String> = vec![];
        if sentence_start {
            run.push(START.to_string());
        }
        let flush = |run: &mut Vec<String>, phrases: &mut crate::phrases::Phrases, next_start: bool| {
            if run.iter().filter(|w| *w != START).count() >= 2 {
                phrases.learn(run, app);
            }
            run.clear();
            if next_start {
                run.push(START.to_string());
            }
        };
        for tok in text.split_whitespace() {
            let c = core(tok);
            let lead = tok.starts_with(|ch: char| !ch.is_alphanumeric());
            let trail = tok.chars().next_back().unwrap_or(' ');
            let w = lc(c);
            let known = wordlike(&w) && (self.data.lexicon.lookup_str(&w).is_some_and(|id| self.data.lexicon.flags(id) & FLAG_NOSUGGEST == 0) || self.personal.is_user_or_learned_word(&w));
            if lead || !known {
                flush(&mut run, &mut self.phrases, false);
            }
            if !known {
                continue;
            }
            run.push(w);
            if !trail.is_alphanumeric() {
                flush(&mut run, &mut self.phrases, is_sentence_end(trail));
            }
        }
        flush(&mut run, &mut self.phrases, false);
    }

    pub fn phrases(&self) -> &crate::phrases::Phrases {
        &self.phrases
    }

    pub fn phrases_mut(&mut self) -> &mut crate::phrases::Phrases {
        &mut self.phrases
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_words_stop_at_punctuation() {
        assert_eq!(context_words(""), (None, Some("^".into())));
        assert_eq!(context_words("Thanks for "), (Some("thanks".into()), Some("for".into())));
        assert_eq!(context_words("Thanks "), (Some("^".into()), Some("thanks".into())));
        assert_eq!(context_words("Done. Thanks "), (Some("^".into()), Some("thanks".into())));
        assert_eq!(context_words("Done. "), (None, Some("^".into())));
        assert_eq!(context_words("yes, "), (None, None));
        assert_eq!(context_words("a, thanks for "), (Some("thanks".into()), Some("for".into())));
        assert_eq!(context_words("see (for "), (None, Some("for".into())));
        assert_eq!(context_words("line\n"), (None, Some("^".into())));
        assert_eq!(context_words("the"), (None, None), "glued: the word is still being typed");
        assert_eq!(context_words("on 42 "), (None, None));
    }
}
