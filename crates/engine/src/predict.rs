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
use crate::correct::{LangMix, lm_logp_mixed};
use crate::keyboard::Layout;
use crate::lang;
use crate::lexicon::{FLAG_ABBR, FLAG_NOSUGGEST, FLAG_PROPER, LANG_EN, LANG_FR};
use crate::phrases::{GLOBAL, START};
use crate::token::{lower, strip_accent};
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

/// FST fallback cap when `n_pre >= 3` and `prefix2` returned few matches.
const MAX_SCAN: usize = 2_000;
/// Top frequent suggestible words kept as next-word fallback.
const TOP_UNI: usize = 256;
/// Max frequency-ordered words cached per 2-char prefix bucket.
const PREFIX2_CAP: usize = 96;
/// Candidates kept from the lexicon side.
const KEEP: usize = 40;

pub(crate) struct SuggestIndex {
    top_uni: Vec<u32>,
    prefix2: HashMap<[char; 2], Bucket>,
    prefix2_folded: HashMap<[char; 2], Bucket>,
}

/// One prefix bucket: the ids, most frequent first, with their forms side by side in one
/// block and the proper-noun flag (what the scan reads for every word, read in order).
struct Bucket {
    ids: Vec<u32>,
    proper: Vec<bool>,
    text: String,
    ends: Vec<u32>,
}

impl Bucket {
    fn new(ids: Vec<u32>, lex: &crate::lexicon::Lexicon) -> Bucket {
        let mut b = Bucket { proper: Vec::with_capacity(ids.len()), text: String::new(), ends: Vec::with_capacity(ids.len()), ids: Vec::new() };
        for &id in &ids {
            b.proper.push(lex.flags(id) & FLAG_PROPER != 0);
            b.text.push_str(lex.form(id));
            b.ends.push(b.text.len() as u32);
        }
        b.ids = ids;
        b
    }

    fn form(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.text[start..self.ends[i] as usize]
    }
}

fn fold_str(s: &str) -> String {
    s.chars().map(strip_accent).collect()
}

/// `fold_str(s).starts_with(folded)` without building the folded string (UTF-8 prefixes end
/// on character boundaries, so comparing char by char gives the same answer).
fn folded_starts_with(s: &str, folded: &str) -> bool {
    let mut it = s.chars().map(strip_accent);
    folded.chars().all(|c| it.next() == Some(c))
}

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

/// A lowercase word as the phrase tables hold it: ’ becomes ', and a French elision is two
/// words, "c'est" -> ("c'", "est"); anything else is one, (None, word).
fn phrase_parts(w: &str) -> (Option<String>, String) {
    let w: String = w.chars().map(|ch| if ch == '’' { '\'' } else { ch }).collect();
    if let Some(pos) = w.find('\'')
        && pos > 0
        && pos + 1 < w.len()
        && lang::ELISIONS.contains(&&w[..pos])
    {
        return (Some(w[..=pos].to_string()), w[pos + 1..].to_string());
    }
    (None, w)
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
    // (learned as two words: "c'est" is "c'" then "est")
    let (head, w2) = phrase_parts(&w2);
    if head.is_some() {
        return (head, Some(w2));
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
                Some(phrase_parts(&lc(core(t))).1)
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
    /// Frequency-ordered prefix and top-unigram suggestion index (computed once).
    fn suggest_idx(&self) -> &SuggestIndex {
        self.suggest_idx.get_or_init(|| {
            let lex = &self.data.lexicon;
            let mut all: Vec<(f32, u32)> = Vec::with_capacity(lex.len() / 2);
            let mut by_p2: HashMap<[char; 2], Vec<(f32, u32)>> = HashMap::new();
            let mut by_p2_folded: HashMap<[char; 2], Vec<(f32, u32)>> = HashMap::new();
            for id in 0..lex.len() as u32 {
                let fl = lex.flags(id);
                if fl & (FLAG_NOSUGGEST | FLAG_ABBR) != 0 {
                    continue;
                }
                let form = lex.form(id);
                if !wordlike(form) {
                    continue;
                }
                let fpm = lex.fpm(id);
                if fl & FLAG_PROPER == 0 {
                    all.push((fpm, id));
                }
                let mut chs = form.chars();
                if let (Some(c0), Some(c1)) = (chs.next(), chs.next()) {
                    by_p2.entry([c0, c1]).or_default().push((fpm, id));
                    let (f0, f1) = (strip_accent(c0), strip_accent(c1));
                    if form.chars().any(|c| strip_accent(c) != c) {
                        by_p2_folded.entry([f0, f1]).or_default().push((fpm, id));
                    }
                }
            }
            if all.len() > TOP_UNI {
                all.select_nth_unstable_by(TOP_UNI, |a, b| b.0.total_cmp(&a.0));
                all.truncate(TOP_UNI);
            }
            all.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            let top_uni: Vec<u32> = all.into_iter().map(|(_, id)| id).collect();
            let cap_map = |m: HashMap<[char; 2], Vec<(f32, u32)>>| -> HashMap<[char; 2], Bucket> {
                let mut out = HashMap::with_capacity(m.len());
                for (k, mut v) in m {
                    if v.len() > PREFIX2_CAP {
                        v.select_nth_unstable_by(PREFIX2_CAP, |a, b| b.0.total_cmp(&a.0));
                        v.truncate(PREFIX2_CAP);
                    }
                    v.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
                    out.insert(k, Bucket::new(v.into_iter().map(|(_, id)| id).collect(), lex));
                }
                out
            };
            let prefix2 = cap_map(by_p2);
            let prefix2_folded = cap_map(by_p2_folded);
            SuggestIndex { top_uni, prefix2, prefix2_folded }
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
        let mix = LangMix::new(b.p_fr, p.lang_sharpness);
        let pre = lc(prefix);
        let capital_typed = prefix.chars().next().is_some_and(|c| c.is_uppercase());
        let mut cands: HashMap<String, Cand> = HashMap::new();

        // the lexicon and the bigram model
        let mut lm_total = 0f32;
        let mut top: Vec<(f32, u32)> = Vec::with_capacity(KEEP + 1);
        let mut min_idx = 0usize;
        let mut keep = |lp: f32, id: u32| {
            if top.len() < KEEP {
                if top.is_empty() || lp < top[min_idx].0 {
                    min_idx = top.len();
                }
                top.push((lp, id));
            } else if lp > top[min_idx].0 {
                top[min_idx] = (lp, id);
                min_idx = 0;
                for (i, &(v, _)) in top.iter().enumerate().skip(1) {
                    if v < top[min_idx].0 {
                        min_idx = i;
                    }
                }
            }
        };
        let idx = self.suggest_idx();
        let (elision_head, match_pre) = match pre.find(['\'', '’']) {
            Some(pos) if pos > 0 && pos < pre.len() - 1 => {
                let apos_len = pre[pos..].chars().next().map_or(1, |c| c.len_utf8());
                let (h, t) = pre.split_at(pos + apos_len);
                (Some(h), t)
            }
            _ => (None, pre.as_str()),
        };
        let n_match = match_pre.chars().count();
        let match_pre_folded = fold_str(match_pre);
        let mut elision_top: Vec<(f32, u32)> = Vec::new();
        if n_pre > 0 && n_match >= 2 {
            let mut scan_prefix = |needle: &str, penalty: f32| -> usize {
                let needle_folded = fold_str(needle);
                let mut chs = needle_folded.chars();
                let mut hits = 0usize;
                let mut seen_ids: smallvec::SmallVec<[u32; 128]> = smallvec::SmallVec::new();
                if let (Some(c0), Some(c1)) = (chs.next(), chs.next()) {
                    for bucket in [idx.prefix2.get(&[c0, c1]), idx.prefix2_folded.get(&[c0, c1])].into_iter().flatten() {
                        for (k, &id) in bucket.ids.iter().enumerate() {
                            if seen_ids.contains(&id) {
                                continue;
                            }
                            if bucket.proper[k] && !capital_typed {
                                continue;
                            }
                            let form = bucket.form(k);
                            let exact = form.starts_with(needle);
                            let folded = !exact && folded_starts_with(form, &needle_folded);
                            if !exact && !folded {
                                continue;
                            }
                            seen_ids.push(id);
                            let lp = lm_logp_mixed(&self.data, p, id, b.prev1_id, mix) + if exact { 0.0 } else { (penalty * 0.85f32).ln() };
                            lm_total += lp.exp();
                            if form.chars().count() >= n_match + p.suggest_min_added {
                                if elision_head.is_some() {
                                    elision_top.push((lp, id));
                                } else {
                                    keep(lp, id);
                                }
                                hits += 1;
                            }
                        }
                    }
                }
                if n_match >= 3 && hits < 16 {
                    use fst::Streamer;
                    let mut s = lex.prefix_stream(needle);
                    let mut n = 0;
                    while let Some((form, id)) = s.next() {
                        n += 1;
                        if n > MAX_SCAN {
                            break;
                        }
                        let id = id as u32;
                        if seen_ids.contains(&id) {
                            continue;
                        }
                        let fl = lex.flags(id);
                        if fl & (FLAG_NOSUGGEST | FLAG_ABBR) != 0 || (fl & FLAG_PROPER != 0 && !capital_typed) {
                            continue;
                        }
                        let lp = lm_logp_mixed(&self.data, p, id, b.prev1_id, mix) + if penalty < 1.0 { penalty.ln() } else { 0.0 };
                        lm_total += lp.exp();
                        if std::str::from_utf8(form).is_ok_and(|f| f.chars().count() >= n_match + p.suggest_min_added) {
                            if elision_head.is_some() {
                                elision_top.push((lp, id));
                            } else {
                                keep(lp, id);
                            }
                        }
                    }
                }
                hits
            };
            let got = scan_prefix(match_pre, 1.0);
            // 1-swap typo-tolerant completion when exact+folded prefix returned nothing
            if n_match >= 4 && elision_head.is_none() && got == 0 {
                let mut chars: Vec<char> = match_pre.chars().collect();
                for i in 0..chars.len() - 1 {
                    if chars[i] == chars[i + 1] {
                        continue;
                    }
                    chars.swap(i, i + 1);
                    let swapped: String = chars.iter().collect();
                    scan_prefix(&swapped, 0.75);
                    chars.swap(i, i + 1);
                }
            }
        } else if n_pre == 0 {
            let mut next_ids: smallvec::SmallVec<[u32; 128]> = smallvec::SmallVec::new();
            if let Some(prev) = b.prev1_id {
                for id in self.data.lm_en.top_followers(prev).chain(self.data.lm_fr.top_followers(prev)) {
                    let fl = lex.flags(id);
                    // (an elision, "d'", is glued to its word: never a next word with a space)
                    if fl & (FLAG_NOSUGGEST | FLAG_ABBR) != 0 || lex.form(id).ends_with(['\'', '’']) {
                        continue;
                    }
                    if !next_ids.contains(&id) {
                        next_ids.push(id);
                    }
                }
            }
            for &id in idx.top_uni.iter().take(64) {
                if !next_ids.contains(&id) && !lex.form(id).ends_with(['\'', '’']) {
                    next_ids.push(id);
                }
            }
            for id in next_ids {
                let lp = lm_logp_mixed(&self.data, p, id, b.prev1_id, mix);
                keep(lp, id);
            }
        }
        let lm_p = |lp: f32| if n_pre > 0 { if lm_total > 0.0 { lp.exp() / lm_total } else { 0.0 } } else { lp.exp() };
        if let Some(head) = elision_head {
            elision_top.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (lp, id) in elision_top.into_iter().take(KEEP) {
                cands.insert(format!("{head}{}", lex.form(id)), Cand { id: Some(id), lm: lm_p(lp), ..Default::default() });
            }
        } else {
            for (lp, id) in top {
                cands.insert(lex.form(id).to_string(), Cand { id: Some(id), lm: lm_p(lp), ..Default::default() });
            }
        }
        // Personal user & learned words in prefix completion
        // (a word of the user's gets the share the dictionary leaves: shown when the dictionary
        // has nothing likely for the prefix, never over a word it is sure of; kept in the
        // user's casing, "WinAutocorrect", when the dictionary does not know it)
        if n_pre >= 2 && elision_head.is_none() {
            let best = cands.values().map(|c| c.lm).fold(0.0f32, f32::max);
            let share = 0.35 * (1.0 - best).max(0.0);
            if share > 0.0 {
                for w in self.personal.all_words() {
                    let w_lc = lc(w);
                    if w_lc.chars().count() < n_pre + p.suggest_min_added {
                        continue;
                    }
                    let hit = w_lc.starts_with(&pre) || folded_starts_with(&w_lc, &match_pre_folded);
                    if !hit || cands.contains_key(&w_lc) {
                        continue;
                    }
                    let key = if lex.lookup_str(&w_lc).is_none() && w != w_lc { w.to_string() } else { w_lc };
                    cands.entry(key).or_insert(Cand { id: None, lm: share, ..Default::default() });
                }
            }
        }

        // the user's phrases: smooth interpolation between trigram and bigram context
        let (w1, w2) = context_words(before);
        let tri = w1.as_ref().zip(w2.as_ref()).map(|(a, b)| format!("{a} {b}"));
        let min_len = n_pre + if n_pre > 0 { p.suggest_min_added } else { 1 };
        // (the phrase tables hold both languages: in text that is clearly one of them, a
        // follower the dictionary knows only in the other is not offered; "the" after "^"
        // learned in English text stays out of a French sentence start)
        // ("i" is in both dictionaries but 20+ times more common in English: English)
        let in_lang = |w: &str| {
            let Some(id) = lex.lookup_str(w) else { return true };
            let l = lex.lang(id);
            let (en, fr) = (if l & LANG_EN != 0 { lex.fpm_en(id) } else { 0.0 }, if l & LANG_FR != 0 { lex.fpm_fr(id) } else { 0.0 });
            if b.p_fr >= 0.8 {
                l & LANG_FR != 0 && en <= 20.0 * fr.max(0.01)
            } else if b.p_fr <= 0.2 {
                l & LANG_EN != 0 && fr <= 20.0 * en.max(0.01)
            } else {
                true
            }
        };
        let mut personal = |table: &str| -> f32 {
            let pick = |ctx: Option<&String>| -> (Vec<(String, f32)>, f32) {
                let Some(ctx) = ctx else { return (vec![], 0.0) };
                let tot = self.phrases.total_for(table, ctx);
                let matched = self
                    .phrases
                    .followers(table, ctx)
                    .iter()
                    .filter(|(w, _)| in_lang(w))
                    .filter_map(|(w, c)| {
                        // (an elision is learned as its own word, "l'": offered with the word
                        // that most often follows it, "l'école", never alone)
                        let w = if w.ends_with('\'') {
                            let (next, _) = self.phrases.followers(table, w).iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
                            format!("{w}{next}")
                        } else {
                            w.clone()
                        };
                        (w.starts_with(&pre) && w.chars().count() >= min_len).then_some((w, *c))
                    })
                    .collect();
                (matched, tot)
            };
            let (f_tri, tot_tri) = pick(tri.as_ref());
            let (f_bi, tot_bi) = pick(w2.as_ref());
            let w_tri = if tot_tri > 0.0 { tot_tri / (tot_tri + 2.0) } else { 0.0 };
            let mut combined: HashMap<String, f32> = HashMap::new();
            for (w, c) in &f_tri {
                let share = w_tri * (*c / (tot_tri + 0.5));
                *combined.entry(w.clone()).or_default() += share;
            }
            for (w, c) in &f_bi {
                let share = (1.0 - w_tri) * (*c / (tot_bi + 0.5));
                *combined.entry(w.clone()).or_default() += share;
            }
            let n = if tot_tri > 0.0 { tot_tri.max(tot_bi * 0.5) } else { tot_bi };
            for (w, share) in combined {
                let e = cands.entry(w.clone()).or_insert_with(|| {
                    let id = lex.lookup_str(&w);
                    let lm = id.map(|id| lm_p(lm_logp_mixed(&self.data, p, id, b.prev1_id, mix))).unwrap_or(0.0);
                    Cand { id, lm, ..Default::default() }
                });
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

        // (the best one decides whether anything shows; only those likely enough to show are
        // cased and sorted: the same list as casing and sorting them all first)
        let scored: Vec<(String, Cand, f32)> = cands.into_iter().filter(|(w, _)| *w != pre).map(|(w, c)| {
            let sp = a * c.app + g * c.glob + l * c.lm;
            (w, c, sp)
        }).collect();
        let min = if n_pre > 0 { p.suggest_min_p } else { p.suggest_next_min_p };
        if scored.iter().map(|x| x.2).max_by(|x, y| x.total_cmp(y)).is_none_or(|best| best < min) {
            return vec![];
        }
        let mut out: Vec<Suggestion> = scored
            .into_iter()
            .filter(|x| x.2 >= p.suggest_alt_min_p)
            .map(|(w, c, sp)| {
                let word = self.cased(&w, c.id, prefix, b.sentence_start && !b.after_colon);
                Suggestion { word, p: sp, personal: c.app > 0.0 || c.glob > 0.0 }
            })
            .collect();
        out.sort_by(|x, y| y.p.total_cmp(&x.p).then_with(|| x.word.cmp(&y.word)));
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
        let is_known = |w: &str| {
            wordlike(w)
                && (self.data.lexicon.lookup_str(w).is_some_and(|id| self.data.lexicon.flags(id) & FLAG_NOSUGGEST == 0)
                    || self.personal.is_user_or_learned_word(w))
        };
        for tok in text.split_whitespace() {
            let c = core(tok);
            let lead = tok.starts_with(|ch: char| !ch.is_alphanumeric());
            let trail = tok.chars().next_back().unwrap_or(' ');
            if lead {
                flush(&mut run, &mut self.phrases, false);
            }
            // (the same split as the lookup's `context_words`)
            let (el, w) = phrase_parts(&lc(c));
            if let Some(el) = el {
                if is_known(&el) && is_known(&w) {
                    run.push(el);
                    run.push(w);
                } else {
                    flush(&mut run, &mut self.phrases, false);
                }
            } else if is_known(&w) {
                run.push(w);
            } else {
                flush(&mut run, &mut self.phrases, false);
            }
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

    #[test]
    fn the_folded_prefix_test_needs_no_folded_copy() {
        let words = ["école", "ecole", "éc", "e", "", "été", "ete", "être", "etre", "cœur", "coeur", "ça", "ca", "naïve", "naive", "noël"];
        for a in words {
            for b in words {
                let folded = fold_str(b);
                assert_eq!(folded_starts_with(a, &folded), fold_str(a).starts_with(&folded), "{a} / {b}");
            }
        }
    }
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
        // (French elisions are two words, as learned)
        assert_eq!(context_words("Alors c'est "), (Some("c'".into()), Some("est".into())));
        assert_eq!(context_words("Alors c’est "), (Some("c'".into()), Some("est".into())));
        assert_eq!(context_words("l'école est "), (Some("école".into()), Some("est".into())));
        assert_eq!(context_words("I don't "), (Some("i".into()), Some("don't".into())));
        assert_eq!(context_words("see (for "), (None, Some("for".into())));
        assert_eq!(context_words("line\n"), (None, Some("^".into())));
        assert_eq!(context_words("the"), (None, None), "glued: the word is still being typed");
        assert_eq!(context_words("on 42 "), (None, None));
    }
}
