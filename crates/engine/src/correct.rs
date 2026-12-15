//! The unknown-word pipeline: candidates (accent skeleton, doubled letters, SymSpell, split
//! words), the noisy-channel score (keyboard edit cost against a bigram mixed across EN and FR
//! by the running language estimate), the protection score of 02 §4.2, and the decision rule
//! `gain > tau_base + k * protect` with the distance, frequency and runner-up conditions of 02 §2.3.
//! Nothing here allocates: candidates live in SmallVecs on the stack.
//! Pure parts (tested): the protection logistic, the decision rules (through lib.rs tests).
//! Doc: docs/ENGINE.md §3–§4.

use smallvec::SmallVec;

use crate::dataset::DataSet;
use crate::keyboard::{Alignment, KeyboardModel, Relation};
use crate::lang::Before;
use crate::lexicon::{FLAG_CASED, FLAG_NOSUGGEST, LANG_EN, LANG_FR};
use crate::lid::LidScore;
use crate::params::Params;
use crate::personal::Personal;
use crate::token::{Casing, Chars, MAX_WORD, hash_chars, osa_distance, pronounceable};

/// Where a candidate came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Src {
    Accent,
    Doubled,
    SymSpell,
    Split,
}

/// A scored candidate.
#[derive(Clone, Copy, Debug)]
pub struct Cand {
    pub id: u32,
    /// The second word of a split.
    pub id2: Option<u32>,
    pub dist: u8,
    pub src: Src,
    pub align: Alignment,
    /// ln P_lm(candidate | context), mixed across languages.
    pub lm: f32,
    /// λ·lm − edit cost − λ·log P(unknown): log-odds over leaving the word.
    pub gain: f32,
    pub fpm: f32,
    pub lang: u8,
}

pub type Cands = SmallVec<[Cand; 64]>;

/// The frequency (per million) of `id` in language `lang`: the lexicon's, or when the lexicon
/// has none (378k French forms carry 0), the n-gram corpus count (so a rare inflection the corpus
/// did see can still be a target).
pub fn fpm_in(data: &DataSet, id: u32, lang: u8) -> f32 {
    let (lex, lm) = if lang == LANG_EN { (data.lexicon.fpm_en(id), &data.lm_en) } else { (data.lexicon.fpm_fr(id), &data.lm_fr) };
    if lex > 0.0 || data.lexicon.lang(id) & lang == 0 {
        return lex;
    }
    let c = lm.uni_count(id);
    if c == 0 || lm.total() == 0 { 0.0 } else { c as f32 * 1e6 / lm.total() as f32 }
}

/// The larger of the two language frequencies, corpus fallback included.
pub fn fpm_any(data: &DataSet, id: u32) -> f32 {
    fpm_in(data, id, LANG_EN).max(fpm_in(data, id, LANG_FR))
}

/// The lexicon frequency of `id` in language `lang` as a probability.
fn p_uni(data: &DataSet, id: u32, lang: u8, p: &Params) -> f32 {
    let fpm = fpm_in(data, id, lang);
    if fpm > 0.0 { fpm / 1e6 } else { p.log_p_oov_lang.exp() }
}

/// Precomputed EN/FR mixture weights for scoring many candidates against the same context.
#[derive(Clone, Copy, Debug)]
pub struct LangMix {
    pub log_w_en: f32,
    pub log_w_fr: f32,
}

impl LangMix {
    #[inline]
    pub fn new(p_fr: f32, sharpness: f32) -> Self {
        let a_fr = p_fr.clamp(1e-3, 1.0 - 1e-3).powf(sharpness);
        let a_en = (1.0 - p_fr).clamp(1e-3, 1.0 - 1e-3).powf(sharpness);
        let w_fr = a_fr / (a_fr + a_en);
        let w_en = 1.0 - w_fr;
        LangMix { log_w_en: w_en.ln(), log_w_fr: w_fr.ln() }
    }
}

/// ln of the mixture (1 − p_fr)·P_en(w | prev) + p_fr·P_fr(w | prev), using precomputed weights.
#[inline]
pub fn lm_logp_mixed(data: &DataSet, p: &Params, id: u32, prev: Option<u32>, mix: LangMix) -> f32 {
    let en = data.lm_en.logp(id, prev, p_uni(data, id, LANG_EN, p), p.log_backoff);
    let fr = data.lm_fr.logp(id, prev, p_uni(data, id, LANG_FR, p), p.log_backoff);
    let a = en + mix.log_w_en;
    let b = fr + mix.log_w_fr;
    let m = a.max(b);
    m + ((a - m).exp() + (b - m).exp()).ln()
}

/// ln of the mixture (1 − p_fr)·P_en(w | prev) + p_fr·P_fr(w | prev).
pub fn lm_logp(data: &DataSet, p: &Params, id: u32, prev: Option<u32>, p_fr: f32) -> f32 {
    // (the estimate is sharpened: at P(fr) = 0.1 the French model weighs 1/81, not 1/9, so a
    // French word one adjacent key away does not beat the English word the context wants)
    lm_logp_mixed(data, p, id, prev, LangMix::new(p_fr, p.lang_sharpness))
}

/// How much the candidate `id` predicts the word typed after it (read-ahead):
/// `w_right · (ln P(next | id) − ln P(next))`, 0 without a next word.
#[inline]
pub fn right_context(data: &DataSet, p: &Params, id: u32, before: &Before) -> f32 {
    match before.next1_id {
        Some(next) if p.w_right > 0.0 => p.w_right * (lm_logp(data, p, next, Some(id), before.p_fr) - lm_logp(data, p, next, None, before.p_fr)),
        _ => 0.0,
    }
}

/// The alignment of two words with one skeleton: one accent cost per differing letter, no
/// position penalty (cœur/coeur align letter by letter once the ligature is expanded).
fn accent_alignment(form: &[char], typed: &[char], cost_sub_accent: f32) -> Alignment {
    let a = Chars::from_slice(form).expand_ligatures();
    let b = Chars::from_slice(typed).expand_ligatures();
    let (a, b) = (a.as_slice(), b.as_slice());
    let mut diffs = 0;
    let mut first = false;
    for i in 0..a.len().max(b.len()) {
        if a.get(i) != b.get(i) {
            diffs += 1;
            if i == 0 {
                first = true;
            }
        }
    }
    Alignment { cost: cost_sub_accent * diffs.max(1) as f32, first_letter: first, far_key: false, accents_only: true }
}

fn form_chars(data: &DataSet, id: u32, buf: &mut [char; MAX_WORD]) -> usize {
    let mut n = 0;
    for ch in data.lexicon.form(id).chars() {
        if n >= MAX_WORD {
            break;
        }
        buf[n] = ch;
        n += 1;
    }
    n
}

/// What the generators and the scorer need.
pub struct Scorer<'a> {
    data: &'a DataSet,
    params: &'a Params,
    kb: &'a KeyboardModel,
    personal: &'a Personal,
    now: u64,
    /// What every candidate of one word shares: (P(fr) bits, next word, the language mix, the
    /// next word's own score), worked out once and not once per candidate.
    shared: std::cell::Cell<Option<(u32, Option<u32>, LangMix, Option<f32>)>>,
}

impl<'a> Scorer<'a> {
    pub fn new(data: &'a DataSet, params: &'a Params, kb: &'a KeyboardModel, personal: &'a Personal, now: u64) -> Scorer<'a> {
        Scorer { data, params, kb, personal, now, shared: std::cell::Cell::new(None) }
    }

    /// The language mix and the next word's score without the candidate (`right_context`'s
    /// second term) for this context.
    fn shared(&self, before: &Before) -> (LangMix, Option<f32>) {
        let key = (before.p_fr.to_bits(), before.next1_id);
        if let Some((bits, next, mix, base)) = self.shared.get()
            && (bits, next) == key
        {
            return (mix, base);
        }
        let p = self.params;
        let mix = LangMix::new(before.p_fr, p.lang_sharpness);
        let base = before.next1_id.map(|n| lm_logp_mixed(self.data, p, n, None, mix));
        self.shared.set(Some((key.0, key.1, mix, base)));
        (mix, base)
    }

    fn push(&self, out: &mut Cands, id: u32, id2: Option<u32>, dist: u8, src: Src, typed: &[char], typed_str: &str, before: &Before) {
        if out.iter().any(|c| c.id == id && c.id2 == id2) {
            return;
        }
        let p = self.params;
        let lx = &self.data.lexicon;
        // (= lm_logp and right_context, with what all candidates share worked out once)
        let (mix, right_base) = self.shared(before);
        let right = |w: u32| match (before.next1_id, right_base) {
            (Some(next), Some(base)) if p.w_right > 0.0 => p.w_right * (lm_logp_mixed(self.data, p, next, Some(w), mix) - base),
            _ => 0.0,
        };
        let (cost, align, lm, fpm, lang) = match id2 {
            None => {
                let mut buf = [' '; MAX_WORD];
                let n = form_chars(self.data, id, &mut buf);
                let align = if src == Src::Accent { accent_alignment(&buf[..n], typed, p.cost_sub_accent) } else { self.kb.align(&buf[..n], typed) };
                let mut cost = align.cost;
                let strength = self.personal.pair_strength(typed_str, lx.form(id), self.now, p);
                if strength > 0.0 {
                    cost -= (strength * p.bonus_personal_pair).min(p.bonus_personal_pair_cap);
                }
                let lm = lm_logp_mixed(self.data, p, id, before.prev1_id, mix) + right(id);
                (cost, align, lm, fpm_any(self.data, id), lx.lang(id))
            }
            Some(b) => {
                let lm = lm_logp_mixed(self.data, p, id, before.prev1_id, mix) + lm_logp_mixed(self.data, p, b, Some(id), mix) + right(b);
                let align = Alignment { cost: p.cost_split, ..Default::default() };
                (p.cost_split, align, lm, fpm_any(self.data, id).min(fpm_any(self.data, b)), lx.lang(id) & lx.lang(b))
            }
        };
        // (two independent slips are rarer than their costs add up to: Damerau's 80 % single errors)
        let cost = if dist >= 2 { cost + p.cost_d2_penalty } else { cost };
        let gain = p.lambda_lm * (lm - p.log_p_unknown) - cost;
        let cand = Cand { id, id2, dist, src, align, lm, gain, fpm, lang };
        if out.len() < 64 {
            out.push(cand);
        } else if let Some((min_i, min_c)) = out.iter().enumerate().min_by(|a, b| a.1.gain.total_cmp(&b.1.gain))
            && gain > min_c.gain
        {
            out[min_i] = cand;
        }
    }

    /// Generate and score every candidate for the lowercase `typed`, best gain first, pruned.
    /// `allow_sym` is false for the short-word accent path.
    pub fn candidates(&self, typed: &[char], typed_str: &str, before: &Before, allow_sym: bool, allow_split: bool, out: &mut Cands) {
        let p = self.params;
        let data = self.data;
        let n = typed.len();

        // 1. accent skeleton (FR), before anything else: cheap and nearly certain. A non-word that
        // is a French word minus its accents is that word (02 §5.3 a): when the skeleton matches,
        // the accent candidates are the only ones, scored as French text.
        let mut acc: SmallVec<[u32; 8]> = SmallVec::new();
        data.accent.candidates(&data.lexicon, typed, &mut acc);
        if !acc.is_empty() {
            let all_ascii = typed.iter().all(|c| c.is_ascii());
            if (before.p_fr >= p.accent_exclusive_min_p_fr && (all_ascii || acc.iter().any(|&id| data.lexicon.fpm_fr(id) >= 1.0))) || !allow_sym {
                // (French enough: the accent candidates are the whole story)
                let mut fr = before.clone();
                fr.p_fr = fr.p_fr.max(p.accent_as_french_p_fr);
                for &id in &acc {
                    self.push(out, id, None, 1, Src::Accent, typed, typed_str, &fr);
                }
                out.sort_by(|a, b| b.gain.partial_cmp(&a.gain).unwrap_or(std::cmp::Ordering::Equal));
                return;
            }
            // (clearly English text: "Reponse" is more likely "Response" than "Réponse"; the
            // accent candidates compete with the others on the real mixture)
            for &id in &acc {
                self.push(out, id, None, 1, Src::Accent, typed, typed_str, before);
            }
        }
        if !allow_sym {
            return;
        }

        // 2. doubled letters: collapse runs, look the variants up
        let mut buf = [' '; MAX_WORD];
        let mut utf8 = [0u8; MAX_WORD * 4];
        let mut try_variant = |v: &[char], out: &mut Cands| {
            if v.len() == n || v.is_empty() {
                return;
            }
            let c = Chars::from_slice(v);
            if let Some(id) = data.lexicon.lookup(c.utf8(&mut utf8))
                && data.lexicon.flags(id) & FLAG_NOSUGGEST == 0
            {
                let d = osa_distance(typed, v, 2);
                if (1..=2).contains(&d) {
                    self.push(out, id, None, d as u8, Src::Doubled, typed, typed_str, before);
                }
            }
        };
        // every double collapsed to one, in one pass (helllo -> helo is wrong, so also each run to 2)
        let mut k = 0;
        for i in 0..n {
            if i > 0 && typed[i] == typed[i - 1] {
                continue;
            }
            buf[k] = typed[i];
            k += 1;
        }
        try_variant(&buf[..k], out);
        // each run of 3+ reduced to 2, and each single double reduced to 1 (one at a time)
        let mut i = 0;
        while i < n {
            let mut j = i;
            while j < n && typed[j] == typed[i] {
                j += 1;
            }
            let run = j - i;
            if run >= 2 {
                let mut v: SmallVec<[char; MAX_WORD]> = SmallVec::new();
                v.extend_from_slice(&typed[..i]);
                v.extend(std::iter::repeat_n(typed[i], if run >= 3 { 2 } else { 1 }));
                v.extend_from_slice(&typed[j..]);
                try_variant(&v, out);
            }
            i = j;
        }

        // 2b. one letter too many (tyo -> to) or two neighbours swapped (teh -> the), looked up
        // directly: a short target sits in a SymSpell bucket so crowded ("to" is a delete of
        // thousands of words) that its own entry can be cut off by the verify cap
        if n >= 2 {
            let mut v: SmallVec<[char; MAX_WORD]> = SmallVec::new();
            let mut look = |v: &[char], out: &mut Cands| {
                let c = Chars::from_slice(v);
                if let Some(id) = data.lexicon.lookup(c.utf8(&mut utf8))
                    && data.lexicon.flags(id) & FLAG_NOSUGGEST == 0
                    && data.lexicon.fpm(id) >= p.min_fpm_d1
                {
                    self.push(out, id, None, 1, Src::SymSpell, typed, typed_str, before);
                }
            };
            for i in 0..n {
                v.clear();
                v.extend_from_slice(&typed[..i]);
                v.extend_from_slice(&typed[i + 1..]);
                look(&v, out);
            }
            for i in 0..n - 1 {
                if typed[i] == typed[i + 1] {
                    continue;
                }
                v.clear();
                v.extend_from_slice(typed);
                v.swap(i, i + 1);
                look(&v, out);
            }
        }

        // 3. SymSpell
        let max_d = if n >= p.min_len_d2 { 2 } else { 1 };
        let verify_d = if p.min_len_d3 > 0 && n >= p.min_len_d3 { 3 } else { max_d };
        let mut hits: SmallVec<[(u32, u8); 64]> = SmallVec::new();
        data.symspell.candidates_verified_at(&data.lexicon, typed, max_d, verify_d, &mut hits);
        // (02 §1.5: a long word with a distance-1 hit does not need distance-2 candidates; one
        // with a hit at 1 or 2 does not need distance 3)
        let has_d1 = hits.iter().any(|h| h.1 == 1 && (data.lexicon.flags(h.0) & FLAG_NOSUGGEST == 0)) || out.iter().any(|c| c.dist == 1);
        let has_d12 = has_d1 || hits.iter().any(|h| h.1 == 2) || out.iter().any(|c| c.dist == 2);
        hits.retain(|h| h.1 < 3 || !has_d12);
        hits.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| data.lexicon.fpm(b.0).partial_cmp(&data.lexicon.fpm(a.0)).unwrap_or(std::cmp::Ordering::Equal)));
        for &(id, d) in &hits {
            if d == 2 && n >= 8 && has_d1 {
                continue;
            }
            self.push(out, id, None, d, Src::SymSpell, typed, typed_str, before);
        }
        // (a long non-word with no word one slip away, several slips from a real word, is that
        // word: the longer the word, the fewer real words lie that close by chance)
        if !has_d1 && p.min_len_d3 > 0 && n >= p.min_len_d3 {
            let bonus = p.bonus_long_letter * (n + 1 - p.min_len_d3) as f32;
            for c in out.iter_mut().filter(|c| c.dist >= 2 && c.src == Src::SymSpell) {
                c.gain += bonus;
            }
        }

        // 3b. compound accent + 1-char delete (e.g. ecolle -> école, developement -> développement)
        if before.p_fr >= 0.35 && n >= 4 && !has_d1 {
            let mut v: SmallVec<[char; MAX_WORD]> = SmallVec::new();
            let mut acc2: SmallVec<[u32; 8]> = SmallVec::new();
            let mut fbuf = [' '; MAX_WORD];
            for i in 0..n {
                v.clear();
                v.extend_from_slice(&typed[..i]);
                v.extend_from_slice(&typed[i + 1..]);
                acc2.clear();
                data.accent.candidates(&data.lexicon, &v, &mut acc2);
                for &id in &acc2 {
                    let fn_len = form_chars(data, id, &mut fbuf);
                    let d = osa_distance(&fbuf[..fn_len], typed, 2);
                    if (1..=2).contains(&d) {
                        self.push(out, id, None, d as u8, Src::SymSpell, typed, typed_str, before);
                    }
                }
            }
        }

        // 4. missing space: both halves known and frequent, bigram attested in either language
        if allow_split && n >= p.min_len_split.min(4) {
            let mut b1 = [0u8; MAX_WORD * 4];
            let mut b2 = [0u8; MAX_WORD * 4];
            for i in 1..n {
                let short_side = i == 1 || n - i == 1;
                if !short_side && n < p.min_len_split {
                    continue;
                }
                let left = Chars::from_slice(&typed[..i]);
                let right = Chars::from_slice(&typed[i..]);
                if short_side {
                    let ok1 = |c: &Chars| matches!(c.as_slice(), ['a'] | ['i'] | ['à'] | ['y']);
                    if (i == 1 && !ok1(&left)) || (n - i == 1 && !ok1(&right)) {
                        continue;
                    }
                }
                let (Some(a), Some(b)) = (data.lexicon.lookup(left.utf8(&mut b1)), data.lexicon.lookup(right.utf8(&mut b2))) else { continue };
                let min_fpm = if short_side { 25.0 } else { p.min_fpm_split };
                if data.lexicon.fpm(a) < min_fpm || data.lexicon.fpm(b) < min_fpm {
                    continue;
                }
                if (data.lexicon.flags(a) | data.lexicon.flags(b)) & FLAG_NOSUGGEST != 0 {
                    continue;
                }
                if !(data.lm_en.attested(a, b) || data.lm_fr.attested(a, b)) {
                    continue;
                }
                self.push(out, a, Some(b), 1, Src::Split, typed, typed_str, before);
            }
        }

        // language filter (02 §5.2): a candidate only in the weak language is dropped unless it is
        // the only kind at distance 1
        let w_fr = before.p_fr;
        let w_en = 1.0 - w_fr;
        let (weak, dominant) = if w_fr < p.min_lang_weight {
            (LANG_FR, LANG_EN)
        } else if w_en < p.min_lang_weight {
            (LANG_EN, LANG_FR)
        } else {
            (0, 0)
        };
        if weak != 0 {
            let dominant_exists = out.iter().any(|c| c.lang & dominant != 0);
            out.retain(|c| !(c.lang == weak && (c.dist != 1 || dominant_exists)));
        }

        out.sort_by(|a, b| b.gain.partial_cmp(&a.gain).unwrap_or(std::cmp::Ordering::Equal));
        out.truncate(20);
    }
}

/// The soft signals of 02 §4.2, gathered for one word.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct Signals {
    pub cap_mid: bool,
    pub cap_start: bool,
    /// Capitalised at a sentence start and long (6+ letters): more name than typo (SPEC §14.4).
    pub cap_start_long: bool,
    pub confident: bool,
    pub hesitant: bool,
    pub session_seen: u32,
    /// A close variant (±s) of the word is in the window set.
    pub window_near: bool,
    pub nearest_d2: bool,
    pub rare_target: bool,
    pub first_letter: bool,
    pub far_key: bool,
    pub ambiguous: bool,
    pub long_pronounceable: bool,
    pub lid_neither: bool,
    pub lid_strong: bool,
    pub after_determiner: bool,
    pub place_prep: bool,
}

impl Signals {
    /// The weighted sum in log-odds.
    pub fn log_odds(&self, p: &Params) -> f32 {
        let mut z = p.w_bias;
        let b = |flag: bool, w: f32| if flag { w } else { 0.0 };
        z += b(self.cap_mid, p.w_cap_mid);
        z += b(self.cap_start, p.w_cap_start);
        z += b(self.cap_start_long, p.w_cap_start_long);
        z += b(self.confident, p.w_confident);
        z += b(self.hesitant, p.w_hesitant);
        z += (self.session_seen as f32 * p.w_seen_session).min(p.w_seen_session_cap);
        z += b(self.window_near, p.w_window);
        z += b(self.nearest_d2, p.w_nearest_d2);
        z += b(self.rare_target, p.w_rare_target);
        z += b(self.first_letter, p.w_first_letter);
        z += b(self.far_key, p.w_far_key);
        z += b(self.ambiguous, p.w_ambiguous);
        z += b(self.long_pronounceable, p.w_long_pronounceable);
        z += b(self.lid_neither, p.w_lid_neither);
        z += b(self.lid_strong, p.w_lid_strong);
        z += b(self.after_determiner, p.w_after_determiner);
        z += b(self.place_prep, p.w_place_prep);
        z
    }

    /// The protection score in [0, 1].
    pub fn protect(&self, p: &Params) -> f32 {
        1.0 / (1.0 + (-self.log_odds(p)).exp())
    }
}

/// Gather the signals for `typed` (original casing) given the scored candidates.
pub fn signals(p: &Params, typed: &[char], typed_lower: &[char], shape: Casing, before: &Before, confident: Option<bool>, session_seen: u32, window: Option<&std::collections::HashSet<u64>>, lid: LidScore, cands: &Cands) -> Signals {
    let mut s = Signals { session_seen, ..Default::default() };
    match shape {
        Casing::Capitalised if before.sentence_start => {
            s.cap_start = true;
            s.cap_start_long = typed.iter().filter(|c| c.is_alphabetic()).count() >= p.cap_long_len;
        }
        Casing::Capitalised => s.cap_mid = true,
        _ => {}
    }
    match confident {
        Some(true) => s.confident = true,
        Some(false) => s.hesitant = true,
        None => {}
    }
    if let Some(w) = window {
        // (the word itself in the window is a hard gate; here a neighbour: Thrallmars / Thrallmar)
        let n = typed_lower.len();
        if n > 3 && typed_lower[n - 1] == 's' && w.contains(&hash_chars(&typed_lower[..n - 1])) {
            s.window_near = true;
        }
        let mut plus_s = [' '; MAX_WORD + 1];
        plus_s[..n].copy_from_slice(typed_lower);
        plus_s[n] = 's';
        if n < MAX_WORD && w.contains(&hash_chars(&plus_s[..n + 1])) {
            s.window_near = true;
        }
    }
    if let Some(best) = cands.first() {
        s.nearest_d2 = cands.iter().all(|c| c.dist >= 2);
        s.rare_target = best.fpm < p.rare_target_fpm;
        s.first_letter = best.align.first_letter;
        s.far_key = best.align.far_key;
        if let Some(second) = cands.get(1) {
            s.ambiguous = best.gain - second.gain < p.margin_runner_up;
        }
    }
    s.long_pronounceable = typed.len() >= 8 && pronounceable(typed);
    s.lid_neither = lid.best() < p.lid_neither_below;
    s.lid_strong = lid.best() > p.lid_strong_above;
    s.after_determiner = before.prev_is_determiner;
    s.place_prep = before.prev_is_place_prep && matches!(shape, Casing::Capitalised);
    s
}

/// Why the best candidate was not applied (for dumps), or `Applied`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Verdict {
    Applied,
    NoCandidate,
    Protected,
    DistanceTwoBlocked,
    TooRare,
    ShortWordNoBigram,
    Ambiguous,
    BelowThreshold,
    Suppressed,
}

/// The decision over the scored candidates. Returns the chosen candidate index and confidence.
/// English prefixes and suffixes that make new words from known ones.
const PREFIXES: &[&str] = &["anti", "co", "counter", "inter", "mis", "multi", "non", "on", "out", "over", "post", "pre", "re", "self", "semi", "sub", "super", "un", "under"];
const SUFFIXES: &[&str] = &["able", "er", "ers", "ful", "ism", "less", "ment", "ments", "ness", "ship", "wear", "ware", "wise"];

/// A long unknown word built from known parts (a prefix and a word, a word and a suffix, or two
/// common words): `unprofessionalism`, `knowledgement`, `dancewear`, `gamestop`. Such a word is
/// meant as typed far more often than it is two slips from another word.
pub fn made_of_parts(data: &DataSet, lower: &str) -> bool {
    if lower.chars().count() < 8 || !lower.chars().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    let known = |w: &str, min_fpm: f32| data.lexicon.lookup_str(w).is_some_and(|id| fpm_in(data, id, LANG_EN) >= min_fpm);
    let prefixed = PREFIXES.iter().any(|pre| lower.strip_prefix(pre).is_some_and(|rest| rest.len() >= 6 && known(rest, 0.5)));
    let suffixed = SUFFIXES.iter().any(|suf| lower.strip_suffix(suf).is_some_and(|stem| stem.len() >= 5 && known(stem, 0.5)));
    let compound = (4..=lower.len() - 4).any(|i| known(&lower[..i], 10.0) && known(&lower[i..], 10.0));
    prefixed || suffixed || compound
}

/// Two forms of one word by the regular endings: tomato / tomatoes, service / services,
/// depart / departing, country / countries / country's, successful / successfully.
pub fn same_word(a: &str, b: &str) -> bool {
    // (every stem a word may have: itself, less one ending, and less a final e or y after that)
    fn stems(w: &str) -> Vec<String> {
        let w = w.to_lowercase().replace('\u{2019}', "'");
        let mut out = vec![w.clone()];
        for end in ["'s", "ies", "ied", "ing", "es", "ed", "ly", "s", "d"] {
            if let Some(s) = w.strip_suffix(end)
                && s.chars().count() >= 3
            {
                out.push(s.to_string());
            }
        }
        for k in 0..out.len() {
            if let Some(s) = out[k].strip_suffix(['e', 'y'])
                && s.chars().count() >= 3
            {
                out.push(s.to_string());
            }
        }
        out
    }
    if a.eq_ignore_ascii_case(b) {
        return false;
    }
    let sa = stems(a);
    stems(b).iter().any(|x| sa.contains(x))
}

/// `typed` is `word` with a regular ending added (`conferenced`, `counterparties`): a form the
/// dictionary lacks, typed on purpose. A bare `s` is not one: an extra s is a common slip.
pub fn inflected_from(typed: &str, word: &str) -> bool {
    let t = typed.to_lowercase();
    word.chars().count() >= 5
        && t.strip_prefix(&word.to_lowercase()).is_some_and(|end| matches!(end, "es" | "ed" | "ing" | "er" | "ers" | "ly") || (end == "d" && word.ends_with('e')))
}

/// When `c` and its runner-up `r` are forms of one word: Some(true) if only `c` ends with the
/// typed word's last letter, Some(false) if only `r` does, else None (still in doubt).
fn form_by_ending(data: &DataSet, typed: &str, c: &Cand, r: &Cand) -> Option<bool> {
    if c.id2.is_some() || r.id2.is_some() {
        return None;
    }
    let (cf, rf) = (data.lexicon.form(c.id), data.lexicon.form(r.id));
    if !same_word(cf, rf) {
        return None;
    }
    let last = typed.chars().last()?.to_lowercase().next();
    let fits = |w: &str| w.chars().last() == last;
    match (fits(cf), fits(rf)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

pub fn decide(p: &Params, data: &DataSet, kb: &KeyboardModel, personal: &Personal, typed_str: &str, letters: usize, capitalised: bool, before: &Before, cands: &Cands, protect: f32, n_accent: usize) -> (Verdict, Option<(usize, f32)>) {
    if cands.is_empty() {
        return (Verdict::NoCandidate, None);
    }
    let parts = cands.iter().any(|c| c.dist >= 2) && made_of_parts(data, &typed_str.to_lowercase());
    if protect >= p.protect_no_fix {
        return (Verdict::Protected, None);
    }
    let tau = p.tau_base + p.k_protect * protect;
    let mut verdict = Verdict::BelowThreshold;
    for (i, c) in cands.iter().enumerate() {
        // distance-2 rules (02 §2.3, §4.6: never on a capitalised word)
        if c.dist >= 2 {
            if protect >= p.protect_no_d2 || letters < p.min_len_d2 || capitalised || (parts && c.src != Src::Split) {
                verdict = Verdict::DistanceTwoBlocked;
                continue;
            }
            // (a long word has few neighbours: a rarer target is safe there)
            let floor = if p.min_len_d3 > 0 && letters >= p.min_len_d3 { p.min_fpm_long } else { p.min_fpm_d2 };
            if c.fpm < floor {
                verdict = Verdict::TooRare;
                continue;
            }
        } else if c.fpm < p.min_fpm_d1 && c.src != Src::Split {
            verdict = Verdict::TooRare;
            continue;
        }
        // (a name is not two slips from a lowercase word, `lineatus` is not `Linnaeus`; and a
        // capitalised word one far key from a name is another name, `Hiller` is not `Hitler`,
        // while `Janurary`, `Cincinatti`, `Eurpoean` are the names misspelled)
        if c.id2.is_none()
            && data.lexicon.flags(c.id) & FLAG_CASED != 0
            && ((!capitalised && c.dist >= 2) || (capitalised && c.dist == 1 && data.lexicon.form(c.id).chars().count() == letters && (c.align.far_key || one_far_letter(kb, typed_str, data.lexicon.form(c.id)))))
        {
            verdict = Verdict::Protected;
            continue;
        }
        // (a known word with a regular ending typed on purpose: `conferenced`, `luggages`)
        if c.id2.is_none() && inflected_from(typed_str, data.lexicon.form(c.id)) {
            verdict = Verdict::Protected;
            continue;
        }
        // short words: the bigram with the previous word must be attested for the candidate
        if letters < p.min_len_d1_free && !(c.src == Src::Accent && n_accent == 1) && c.src != Src::Split {
            // (or the pair with the word after it, when it is known: `ths morning`)
            let attested = before.prev1_id.is_some_and(|w1| data.lm_en.attested(w1, c.id) || data.lm_fr.attested(w1, c.id))
                || (c.id2.is_none() && before.next1_id.is_some_and(|w2| data.lm_en.attested(c.id, w2) || data.lm_fr.attested(c.id, w2)));
            // (a missing pair is evidence only when the previous word is common enough for the
            // pair to be expected: after a name or a rare word a frequent target goes through)
            let expected = before.prev1_id.map_or(0.0, |w1| data.lm_en.uni_count(w1).max(data.lm_fr.uni_count(w1)) as f32 * c.fpm / 1e6);
            let plausible = c.dist == 1 && !c.align.far_key && c.align.cost <= p.short_free_max_cost;
            if !attested && !(plausible && c.fpm >= p.short_free_fpm && expected < p.short_expected_min) {
                verdict = Verdict::ShortWordNoBigram;
                continue;
            }
        }
        let suppressed = match c.id2 {
            None => personal.pair_suppressed(typed_str, data.lexicon.form(c.id), p),
            Some(b) => personal.pair_suppressed(typed_str, &format!("{} {}", data.lexicon.form(c.id), data.lexicon.form(b)), p),
        };
        if suppressed {
            verdict = Verdict::Suppressed;
            continue;
        }
        // runner-up margin: doubt means leave it
        // (two edits, or several accent readings of one skeleton, need the 10:1 margin)
        let margin = if c.dist >= 2 || (c.src == Src::Accent && n_accent >= 2) { p.margin_runner_up_d2 } else { p.margin_runner_up };
        // (with the next word read, the scores carry both sides of the context)
        let margin = if before.next1_id.is_some() && c.dist == 1 { margin.min(p.margin_runner_up_read) } else { margin };
        // (a distance-1 candidate is judged against its peers: a frequent word two edits away
        // does not make a single transposition doubtful, 02 §1.5)
        let peer_dist = c.dist.max(1);
        // (a typed final s left out for the possessive beside it, however much rarer that is:
        // `varietys` is variety's, not variety)
        if typed_str.ends_with('s')
            && c.id2.is_none()
            && cands.iter().any(|r| r.dist == c.dist && r.id2.is_none() && data.lexicon.form(r.id).strip_suffix("'s") == Some(data.lexicon.form(c.id)))
        {
            verdict = Verdict::Ambiguous;
            continue;
        }
        if let Some(r) = cands.iter().enumerate().find(|(j, r)| *j != i && r.dist.max(1) <= peer_dist).map(|(_, r)| r)
            && c.gain - r.gain < margin
        {
            // (two forms of one word, tomato / tomatoes: the one that ends as typed)
            match form_by_ending(data, typed_str, c, r) {
                Some(true) => {}
                Some(false) => {
                    verdict = Verdict::Ambiguous;
                    continue;
                }
                None => match pair_tie(p, data, before, capitalised, c, r) {
                    // (the pairs on both sides want this one: on to the threshold)
                    Some(true) => {}
                    // (they want the runner-up: it is weighed next, against this one)
                    Some(false) => {
                        verdict = Verdict::Ambiguous;
                        continue;
                    }
                    None => return (Verdict::Ambiguous, None),
                },
            }
        }
        if c.gain <= tau {
            return (Verdict::BelowThreshold, None);
        }
        let confidence = 1.0 - (-(c.gain - tau) / 3.0).exp();
        return (Verdict::Applied, Some((i, confidence.clamp(0.05, 1.0))));
    }
    (verdict, None)
}

/// Two close one-slip candidates, with the next word read: the raw pair counts on both sides
/// decide when one leads by `tie_pair_margin` (`obviously tke her`: take, not the). Only for
/// the rarer of the two: the pairs overturn the pull of frequency, never add to it (`fom` stays
/// rather than become `for`). Not on a capitalised word or a name. Some(true): `c`;
/// Some(false): `r`; None: still a tie.
/// `a` and `b` differ in one letter, by keys that are not neighbours (`hiller` / `hitler`: the
/// alignment may read it as a dropped t and a doubled l, with no far key in it).
fn one_far_letter(kb: &KeyboardModel, a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect(), b.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect());
    if a.len() != b.len() {
        return false;
    }
    let diff: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    diff.len() == 1 && !matches!(kb.relation(a[diff[0]], b[diff[0]]), Relation::Adjacent | Relation::Diagonal | Relation::Same)
}

fn pair_tie(p: &Params, data: &DataSet, before: &Before, capitalised: bool, c: &Cand, r: &Cand) -> Option<bool> {
    let next = before.next1_id?;
    let cased = |c: &Cand| data.lexicon.flags(c.id) & FLAG_CASED != 0;
    if p.tie_pair_margin <= 0.0 || capitalised || c.dist > 1 || r.dist > 1 || c.id2.is_some() || r.id2.is_some() || cased(c) || cased(r) {
        return None;
    }
    let prev = if before.sentence_start { Some(crate::lm::SENT_START) } else { before.prev1_id };
    let lead = crate::realword::pair_fit(data, before.p_fr, c.id, prev, next) - crate::realword::pair_fit(data, before.p_fr, r.id, prev, next);
    if lead >= p.tie_pair_margin && c.fpm < r.fpm {
        Some(true)
    } else if -lead >= p.tie_pair_margin && r.fpm < c.fpm {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_protection_logistic_matches_the_worked_examples() {
        let p = Params::default();
        let plain = Signals { confident: true, ..Default::default() };
        assert!(plain.protect(&p) < 0.3, "a confident lowercase word is barely protected: {}", plain.protect(&p));
        let hesitant = Signals { hesitant: true, ..Default::default() };
        assert!(hesitant.protect(&p) < 0.1);
        let name_mid = Signals { cap_mid: true, confident: true, ..Default::default() };
        let pr = name_mid.protect(&p);
        assert!(pr >= p.protect_no_d2 && pr < p.protect_no_fix, "capitalised mid-sentence + confident blocks distance 2 only: {pr}");
        let seen = Signals { cap_mid: true, confident: true, session_seen: 1, ..Default::default() };
        assert!(seen.protect(&p) >= p.protect_no_fix, "seen once more and it is untouchable: {}", seen.protect(&p));
        let thorne = Signals { cap_start: true, confident: true, ..Default::default() };
        let t = thorne.protect(&p);
        assert!(t > 0.2 && t < 0.6, "Thorne at sentence start: around 0.4: {t}");
    }
}
