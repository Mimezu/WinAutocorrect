//! WinAutocorrect's correction engine: a pure crate, no Windows dependency. At each word
//! boundary `Engine::decide` takes a `Context` (the text before the word, the word, the key that
//! ended it, the layout, typing stats, the window's word hashes) and answers `Decision::Leave`
//! or `Decision::Replace`. It fixes typos, missing French accents and capitals in English and
//! French, and it never changes a known word's letters or touches anything that looks like a
//! name (docs/SPEC.md §2, §5, §6; docs/research/02-correction-engine.md §10).
//!
//! Pipeline (docs/ENGINE.md §2): field gate → user rules → forced casing → explicit capital
//! patterns → shape gates → context gates → lexicon gates → known word (casing only) →
//! unknown word (candidates, score, protection, decision).
//! Pure parts (tested): everything; the names of 02 §4.2 are in `tests/names.rs`.

pub mod accent;
pub mod caps;
pub mod context;
pub mod correct;
pub mod data;
pub mod dataset;
pub mod eval;
pub mod gates;
pub mod keyboard;
pub mod lang;
pub mod lexicon;
pub mod lid;
pub mod lm;
pub mod params;
pub mod chat;
pub mod participle;
pub mod personal;
pub mod phrases;
pub mod predict;
pub mod pronoun;
pub mod realword;
pub mod symspell;
pub mod token;

use std::collections::HashSet;

pub use context::{Context, Decision, FieldKind, Kind, Reason, TypingStats};
pub use dataset::DataSet;
pub use keyboard::Layout;
pub use params::{Params, Strength};
pub use personal::{Personal, RevertOutcome, Source, TypedOutcome};
pub use phrases::Phrases;
pub use predict::Suggestion;
pub use token::token_hash;

use correct::{Cands, Scorer, Src, Verdict};
use gates::Gate;
use keyboard::KeyboardModel;
use lexicon::{FLAG_CASED, FLAG_FR_LOWER};
use token::{Casing, Chars, MAX_WORD, casing, lower};

/// French elision prefixes: `l'ecole` is `l'` + `ecole` before any gate (docs/M1-DATA-CONTRACT.md).
use lang::ELISIONS;

/// A missing-apostrophe form that is no French word (im, cant, ill) is fixed unless the text is
/// at least this French (an app where French was typed starts each message leaning French).
const CONTRACTION_MAX_P_FR: f32 = 0.85;

/// The engine: read-only data, parameters, keyboard models and the personal model.
pub struct Engine {
    data: DataSet,
    params: Params,
    kb_us: KeyboardModel,
    kb_azerty: KeyboardModel,
    personal: Personal,
    abbreviations: HashSet<String>,
    /// Unix seconds, set by the app before learning calls (0 = unknown).
    now: u64,
    /// The user's word sequences, for suggestions only (predict.rs).
    phrases: phrases::Phrases,
    /// Frequency-ordered prefix and top-unigram suggestion index (built on first use).
    suggest_idx: std::sync::OnceLock<predict::SuggestIndex>,
}

/// What `on_letter` precomputed, so the boundary is a lookup.
#[derive(Clone, Debug)]
pub struct Prepared {
    key: u64,
    decision: Decision,
}

impl Prepared {
    pub fn decision(&self) -> &Decision {
        &self.decision
    }
}

/// Everything the engine looked at, for `eval --dump-errors` and the "why?" button.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Trace {
    pub gate: Option<Gate>,
    pub known: bool,
    pub sentence_start: bool,
    pub p_fr: f32,
    pub protect: f32,
    pub tau: f32,
    pub verdict: Option<Verdict>,
    pub signals: Option<correct::Signals>,
    /// (candidate text, distance, gain, source)
    pub candidates: Vec<(String, u8, f32, Src)>,
}

impl Engine {
    pub fn new(data: DataSet, params: Params) -> Engine {
        let kb_us = KeyboardModel::new(Layout::UsIntl, &params);
        let kb_azerty = KeyboardModel::new(Layout::Azerty, &params);
        Engine { data, params, kb_us, kb_azerty, personal: Personal::new(), abbreviations: lang::default_abbreviations(), now: 0, phrases: phrases::Phrases::new(), suggest_idx: std::sync::OnceLock::new() }
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    /// Replace the parameters (rebuilds the keyboard cost tables).
    pub fn set_params(&mut self, params: Params) {
        self.kb_us = KeyboardModel::new(Layout::UsIntl, &params);
        self.kb_azerty = KeyboardModel::new(Layout::Azerty, &params);
        self.params = params;
    }

    pub fn data(&self) -> &DataSet {
        &self.data
    }

    pub fn personal(&self) -> &Personal {
        &self.personal
    }

    pub fn personal_mut(&mut self) -> &mut Personal {
        &mut self.personal
    }

    /// Forget everything learned (the evaluation harness uses it so no run learns the test set).
    pub fn reset_personal(&mut self) {
        self.personal = Personal::new();
    }

    /// Add an abbreviation after which a period does not start a sentence ("env", "approx").
    pub fn add_abbreviation(&mut self, abbr: &str) {
        self.abbreviations.insert(abbr.trim_end_matches('.').chars().map(lower).collect());
    }

    /// Set the clock (unix seconds) used for decay and timestamps.
    pub fn set_now(&mut self, now: u64) {
        self.now = now;
    }

    /// The lexicon id of the first word of `after` (the read-ahead), if it is a word: nothing
    /// when punctuation comes first (`htis.`), the word must be followed by a space or punctuation
    /// (a word still being typed is not read).
    /// The words a known lower-case word may have been meant as, judged by its two neighbours
    /// (`realword::scan`), with their log-likelihood ratio, best first: for the second look,
    /// which weighs them with the whole sentence. `ctx.typed` is the word's core; `ctx.after`
    /// must hold the next word.
    pub fn real_word_alternatives(&self, ctx: &Context, min_llr: f32) -> Vec<(String, f32)> {
        let p = &self.params;
        let lower: Vec<char> = ctx.typed.chars().map(|c| if c == '\u{2019}' { '\'' } else { c }).collect();
        if lower.iter().any(|c| c.is_uppercase()) {
            return vec![];
        }
        let lower_str: String = lower.iter().collect();
        let Some(id) = self.data.lexicon.lookup_str(&lower_str) else { return vec![] };
        let prior = ctx.p_fr_prior.unwrap_or(match ctx.layout {
            Layout::Azerty => p.lang_prior_azerty,
            _ => p.lang_prior_us,
        });
        let mut before = lang::analyse(ctx.before, &self.data.lexicon, p, prior, &self.abbreviations);
        before.next1_id = self.next_word(ctx.after);
        if before.in_code {
            return vec![];
        }
        realword::scan(&self.data, p, self.kb(ctx.layout), id, &lower, &before)
            .into_iter()
            .filter(|f| f.llr >= min_llr)
            .map(|f| (self.data.lexicon.form(f.id).to_string(), f.llr))
            .collect()
    }

    fn next_word(&self, after: &str) -> Option<u32> {
        let rest = after.trim_start_matches([' ', '\u{a0}']);
        let end = rest.find(|c: char| !(c.is_alphabetic() || c == '\'' || c == '\u{2019}')).unwrap_or(rest.len());
        if end == 0 || end == rest.len() {
            return None;
        }
        let w: String = rest[..end].chars().map(|c| if c == '\u{2019}' { '\'' } else { token::lower(c) }).collect();
        self.data.lexicon.lookup_str(&w)
    }

    /// The very common English word one swap or one neighbouring key from `lower`, attested
    /// after the previous word (or at a sentence start: at least 0.3% of what follows it), if there
    /// is exactly one.
    fn cased_slip(&self, lower: &[char], before: &lang::Before, layout: Layout) -> Option<String> {
        let kb = self.kb(layout);
        let prev = if before.sentence_start { Some(lm::SENT_START) } else { before.prev1_id };
        let prev = prev?;
        let mut found: Option<String> = None;
        let consider = |w: Vec<char>, found: &mut Option<String>| -> bool {
            let s: String = w.iter().collect();
            if let Some(id) = self.data.lexicon.lookup_str(&s)
                && self.data.lexicon.flags(id) & FLAG_CASED == 0
                && correct::fpm_in(&self.data, id, lexicon::LANG_EN) >= 1000.0
                && self.data.lm_en.bigram_count(prev, id) as f32 >= 0.003 * self.data.lm_en.uni_count(prev) as f32
            {
                if found.as_ref().is_some_and(|f| *f != s) {
                    return false;
                }
                *found = Some(s);
            }
            true
        };
        for i in 0..lower.len().saturating_sub(1) {
            let mut w = lower.to_vec();
            w.swap(i, i + 1);
            if w != lower && !consider(w, &mut found) {
                return None;
            }
        }
        for i in 0..lower.len() {
            for c in 'a'..='z' {
                if c != lower[i] && matches!(kb.relation(lower[i], c), keyboard::Relation::Adjacent) {
                    let mut w = lower.to_vec();
                    w[i] = c;
                    if !consider(w, &mut found) {
                        return None;
                    }
                }
            }
        }
        found
    }

    fn kb(&self, layout: Layout) -> &KeyboardModel {
        match layout {
            Layout::Azerty => &self.kb_azerty,
            Layout::Us | Layout::UsIntl => &self.kb_us,
        }
    }

    // --- the app's learning calls ----------------------------------------------------------

    pub fn on_session_start(&mut self) {
        if !self.params.learn_from_typing {
            self.personal.forget_typed();
        }
        self.personal.on_session_start();
    }

    /// A correction stood (the user typed past the next boundary without undoing it).
    pub fn on_correction(&mut self, typed: &str, corrected: &str) {
        self.personal.on_correction(typed, corrected, self.now, &self.params);
    }

    /// The user undid a correction and then edited the word: the change stops for the session,
    /// nothing else is learned (see `on_revert` for an undo whose word is kept).
    pub fn on_reject(&mut self, typed: &str, corrected: &str) {
        self.personal.suppress_for_session(typed, corrected);
    }

    /// The user fixed `typed` into `intended` by hand: a prior for that fix (decays like accepts).
    pub fn on_self_correction(&mut self, typed: &str, intended: &str) {
        self.personal.on_self_correction(typed, intended, self.now, &self.params);
    }

    /// The user undid a correction and kept what they typed.
    pub fn on_revert(&mut self, typed: &str, corrected: &str) -> RevertOutcome {
        self.personal.on_revert(typed, corrected, self.now, &self.params)
    }

    /// A word was typed and left as is. Known words are ignored; unknown ones are counted toward
    /// promotion (02 §3.6) and the app lexicon (02 §4.4).
    pub fn on_word_typed(&mut self, word: &str, stats: Option<TypingStats>, app: Option<&str>) -> TypedOutcome {
        if !self.params.learn_from_typing {
            return TypedOutcome::Nothing;
        }
        let core = word.trim_matches(|c: char| !c.is_alphanumeric());
        if core.is_empty() {
            return TypedOutcome::Nothing;
        }
        let Some(chars) = Chars::new(core) else { return TypedOutcome::Nothing };
        if gates::shape_gate(chars.as_slice()).is_some_and(|g| !matches!(g, Gate::InternalCapitals | Gate::AllCaps | Gate::InnerApostrophe)) {
            return TypedOutcome::Nothing;
        }
        let mut buf = [0u8; MAX_WORD * 4];
        if self.data.lexicon.lookup(chars.to_lower().utf8(&mut buf)).is_some() {
            return TypedOutcome::Nothing;
        }
        let confident = stats.is_none_or(|s| s.confident());
        self.personal.on_unknown_typed(core, confident, app, self.now, &self.params)
    }

    // --- the hot path ----------------------------------------------------------------------

    /// P(French) of the sentence being typed alone, from an even prior (the running estimate
    /// carries the previous sentences' language).
    fn sentence_p_fr(&self, before: &str) -> f32 {
        let start = before.rfind(['.', '!', '?', '…', '\n']).map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
        lang::analyse(&before[start..], &self.data.lexicon, &self.params, 0.5, &self.abbreviations).p_fr
    }

    /// The participle the auxiliary before `lower` calls for: its `-é` form when typed without
    /// the accent (`il a mange` -> `mangé`) or as the infinitive (`j'ai manger` -> `mangé`,
    /// `vous avez mangez`), when frequent enough against the typed word and its other spellings.
    /// A word typed with its final accent elsewhere was spelled on purpose (`elle est prête`).
    fn participle(&self, lower_str: &str, lower: &[char], f: participle::Found) -> Option<String> {
        let lx = &self.data.lexicon;
        let is_fr = |id: u32| lx.lang(id) & lexicon::LANG_FR != 0;
        let fr_f = |w: &str| lx.lookup_str(w).filter(|&id| is_fr(id)).map(|id| lx.fpm_fr(id));
        if let Some(stem) = lower_str.strip_suffix("er").or_else(|| lower_str.strip_suffix("ez"))
            && lower.len() >= 4
        {
            // `c'est aller trop loin`, `j'ai été manger` (spoken: went to eat) keep the infinitive
            if f.ete || (f.ce && f.aux == participle::Aux::Etre) {
                return None;
            }
            let typed_f = fr_f(lower_str)?;
            let cand = format!("{stem}é");
            let cand_f = fr_f(&cand)?;
            // a `-ez` form is rarer than its participle when it is a verb (`chez` is not)
            let ratio = if lower_str.ends_with("ez") { 1.0 } else { participle::verb_ratio(f.aux) };
            return (cand_f >= ratio * typed_f).then_some(cand);
        }
        if lower.iter().any(|c| "àâäéèêëîïôöùûüÿ".contains(*c)) {
            return None;
        }
        let mut ids: smallvec::SmallVec<[u32; 8]> = smallvec::SmallVec::new();
        self.data.accent.candidates(lx, lower, &mut ids);
        let best = ids.iter().copied().filter(|&id| is_fr(id) && participle::participle_shape(lower_str, lx.form(id))).max_by(|&a, &b| lx.fpm_fr(a).total_cmp(&lx.fpm_fr(b)))?;
        let typed_f = fr_f(lower_str).unwrap_or(0.0);
        let rival_f = if f.aux == participle::Aux::Etre { ids.iter().copied().filter(|&id| id != best && is_fr(id) && !participle::participle_shape(lower_str, lx.form(id))).map(|id| lx.fpm_fr(id)).fold(0.0, f32::max) } else { 0.0 };
        (lx.fpm_fr(best) >= participle::min_ratio(f.aux) * typed_f && lx.fpm_fr(best) >= rival_f).then(|| lx.form(best).to_string())
    }

    /// The infinitive a verb before `lower` calls for (`je veux passé` -> `passer`, `vous
    /// devez mangez` -> `manger`), when it is a French word not far rarer than the typed one.
    fn infinitive(&self, lower_str: &str, lower: &[char]) -> Option<String> {
        let stem = lower_str.strip_suffix('é').or_else(|| lower_str.strip_suffix("ez"))?;
        if lower.len() < 4 {
            return None;
        }
        let lx = &self.data.lexicon;
        let fr_f = |w: &str| lx.lookup_str(w).filter(|&id| lx.lang(id) & lexicon::LANG_FR != 0).map(|id| lx.fpm_fr(id));
        let cand = format!("{stem}er");
        let cand_f = fr_f(&cand)?;
        // a `-ez` form is rarer than its infinitive when it is a verb (`aller chez`: `cher`)
        let ratio = if lower_str.ends_with("ez") { 1.0 } else { participle::INFINITIVE_RATIO };
        (cand_f >= ratio * fr_f(lower_str).unwrap_or(0.0)).then_some(cand)
    }

    /// Decide at a word boundary.
    pub fn decide(&self, ctx: &Context) -> Decision {
        self.run(ctx, None)
    }

    /// Decide and explain (allocates; for eval and the UI).
    pub fn explain(&self, ctx: &Context) -> (Decision, Trace) {
        let mut t = Trace::default();
        let d = self.run(ctx, Some(&mut t));
        (d, t)
    }

    /// Called after each letter with the word so far: computes the decision for the word as it
    /// stands. If the boundary comes next, `at_boundary` returns it without recomputing.
    pub fn on_letter(&self, ctx: &Context) -> Prepared {
        Prepared { key: Self::key(ctx), decision: self.run(ctx, None) }
    }

    /// The boundary: a lookup when the word and context match what `on_letter` saw.
    pub fn at_boundary(&self, prepared: &Prepared, ctx: &Context) -> Decision {
        if prepared.key == Self::key(ctx) { prepared.decision.clone() } else { self.run(ctx, None) }
    }

    fn key(ctx: &Context) -> u64 {
        let mut start = ctx.before.len().saturating_sub(300);
        while start < ctx.before.len() && !ctx.before.is_char_boundary(start) {
            start += 1;
        }
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mix_bytes = |h: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *h ^= b as u64;
                *h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        mix_bytes(&mut h, &ctx.before.as_bytes()[start..]);
        mix_bytes(&mut h, b"\0");
        mix_bytes(&mut h, ctx.typed.as_bytes());
        mix_bytes(&mut h, b"\0");
        mix_bytes(&mut h, ctx.after.as_bytes());
        mix_bytes(&mut h, b"\0");
        if let Some(app) = ctx.app {
            mix_bytes(&mut h, app.as_bytes());
        }
        h ^= (ctx.caps_lock as u64) << 60;
        h ^= (ctx.layout as u64) << 56;
        h ^= (ctx.field as u64) << 52;
        h ^= (ctx.boundary as u64) << 36;
        if let Some(st) = ctx.stats {
            h ^= (st.backspaces as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            h ^= (st.max_pause_ms as u64).rotate_left(17);
        }
        h ^= (ctx.p_fr_prior.map(f32::to_bits).unwrap_or(0) as u64).rotate_left(29);
        h ^= (ctx.window_words.map_or(0, |w| w.len()) as u64).rotate_left(43);
        h
    }

    /// The cross-language accent rule: the typed word is known but not (or barely) French, the
    /// context is strongly French, and one French word with the same skeleton is far more likely
    /// there (ça, très, même, déjà after "c'est", "bien", "quand"). "ca. 1900", "that meme" and
    /// "la la land" stay: English context, or the typed form is itself a frequent French word.
    fn accent_cross(&self, id: u32, lower: &Chars, shape: Casing, before: &lang::Before) -> Option<(u32, f32)> {
        let p = &self.params;
        if !p.accent_cross || before.p_fr < p.accent_cross_min_p_fr {
            return None;
        }
        // (a capital mid-sentence is a name: Resonance stays Resonance)
        if !(shape == Casing::Lower || (shape == Casing::Capitalised && before.sentence_start)) {
            return None;
        }
        let lx = &self.data.lexicon;
        let mut sibs: smallvec::SmallVec<[u32; 8]> = smallvec::SmallVec::new();
        self.data.accent.candidates(lx, lower.as_slice(), &mut sibs);
        sibs.retain(|s| lx.flags(*s) & lexicon::FLAG_NOSUGGEST == 0 && lx.fpm_fr(*s) >= p.accent_cross_min_sibling_fpm);
        if sibs.is_empty() {
            return None;
        }
        // (judged inside French only: the English frequency of "the" says nothing about "thé"
        // once the context is French; an unaccented form missing from French is as unlikely as
        // any unknown word there)
        let lp = |w: u32| correct::lm_logp(&self.data, p, w, before.prev1_id, 1.0);
        let mut best = sibs[0];
        let mut best_lp = lp(best);
        let mut second_lp = f32::NEG_INFINITY;
        for &s in &sibs[1..] {
            let v = lp(s);
            if v > best_lp {
                second_lp = best_lp;
                best_lp = v;
                best = s;
            } else if v > second_lp {
                second_lp = v;
            }
        }
        if second_lp.is_finite() && best_lp - second_lp < 2.3 {
            return None;
        }
        let typed_fr = lx.fpm_fr(id);
        if typed_fr > 0.0 && lx.fpm_fr(best) < p.accent_cross_sibling_ratio * typed_fr {
            return None;
        }
        let odds = best_lp - lp(id);
        if odds < p.accent_cross_min_odds {
            return None;
        }
        // (a frequent English word in a French sentence may just be English: "said" stays unless
        // the French bigram vouches for the sibling, "de thé")
        if lx.fpm_en(id) >= p.accent_cross_bigram_above_fpm && !before.prev1_id.is_some_and(|w1| self.data.lm_fr.attested(w1, best)) {
            return None;
        }
        Some((best, (1.0 - (-(odds - p.accent_cross_min_odds) / 3.0).exp()).clamp(0.05, 1.0)))
    }

    fn run(&self, ctx: &Context, trace: Option<&mut Trace>) -> Decision {
        let mut elision_capital = false;
        let d = self.run_inner(ctx, trace, &mut elision_capital);
        if !elision_capital {
            return d;
        }
        // an elision opening a sentence takes the capital: "c'est" -> "C'est", "l'école" -> "L'école"
        let cap_first = |s: &str| -> String {
            let mut out = String::with_capacity(s.len() + 2);
            let mut done = false;
            for ch in s.chars() {
                if !done && ch.is_alphabetic() {
                    out.extend(ch.to_uppercase());
                    done = true;
                } else {
                    out.push(ch);
                }
            }
            out
        };
        match d {
            Decision::Leave => Decision::Replace { text: cap_first(ctx.typed), kind: Kind::Caps, confidence: 0.9, reason: Reason::SentenceStart },
            Decision::Replace { text, kind, confidence, reason } => Decision::Replace { text: cap_first(&text), kind, confidence, reason },
        }
    }

    fn run_inner(&self, ctx: &Context, mut trace: Option<&mut Trace>, elision_capital: &mut bool) -> Decision {
        let p = &self.params;
        if let Some(g) = gates::field_gate(ctx.field) {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(g);
            }
            return Decision::Leave;
        }
        // the word core: wrapping quotes, brackets and sentence punctuation stay as they are,
        // while symbols like @ # / \ _ + remain in `core` so shape_gate rejects them.
        let raw = ctx.typed;
        let is_wrap_open = |c: char| matches!(c, '(' | '[' | '{' | '"' | '\'' | '«' | '“' | '‘' | '¡' | '¿');
        // (a dash right after a word is punctuation: "reviews- this is", "tubes– all")
        let is_wrap_close = |c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\'' | '»' | '”' | '’' | '…' | '-' | '–' | '—');
        let start = raw.find(|c: char| !is_wrap_open(c)).unwrap_or(raw.len());
        let end = raw[start..].rfind(|c: char| !is_wrap_close(c)).map_or(start, |i| start + i + raw[start + i..].chars().next().map_or(1, |c| c.len_utf8()));
        let (mut prefix, mut core, suffix) = (&raw[..start], &raw[start..end], &raw[end..]);
        // (a bracket inside the word is notation, not a typo: one(s), (re)send)
        if core.is_empty() || core.contains(['(', ')', '[', ']']) {
            return Decision::Leave;
        }
        // Notation or two words, never one word to respell: a word that starts with a mark
        // ("-you", ",they", "`honesty"), holds a comma or a long dash between two words
        // ("ago,they", "world—it", "two--fold"), or is cut off with a hyphen ("thr-", "uphi-":
        // the hyphen is the user's, and the word is not finished)
        let first = core.chars().next().unwrap_or(' ');
        if (!first.is_alphanumeric() && !matches!(first, '\'' | '’')) || core.contains([',', '—', '–', '…']) || core.contains("--") || suffix.starts_with('-') {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(Gate::Symbol);
            }
            return Decision::Leave;
        }
        // a French elision (l'ecole, qu’il) is two tokens: the prefix stays, the rest is the word
        let mut elision: Option<&str> = None;
        if let Some(pos) = core.find(['\'', '’']) {
            let head = &core[..pos];
            let apos_len = core[pos..].chars().next().map_or(1, |c| c.len_utf8());
            let head_lc: String = head.chars().map(token::lower).collect();
            if pos + apos_len < core.len() && ELISIONS.contains(&head_lc.as_str()) {
                elision = Some(&core[..pos + apos_len]);
                prefix = &raw[..start + pos + apos_len];
                core = &core[pos + apos_len..];
            }
        }
        let Some(typed) = Chars::new(core) else {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(Gate::TooLong);
            }
            return Decision::Leave;
        };
        let typed_s = typed.as_slice();
        let mut lower_arr = [0 as char; MAX_WORD];
        for (i, &c) in typed_s.iter().enumerate() {
            lower_arr[i] = if c == '’' { '\'' } else { token::lower(c) };
        }
        let lower = Chars::from_slice(&lower_arr[..typed_s.len()]);
        let mut lbuf = [0u8; MAX_WORD * 4];
        let lower_bytes = lower.utf8(&mut lbuf);
        // (the bytes are UTF-8 we just encoded)
        let lower_str = std::str::from_utf8(lower_bytes).unwrap_or("");
        let shape = casing(typed_s);
        let wrap = |text: &str| -> String {
            let mut s = String::with_capacity(prefix.len() + text.len() + suffix.len());
            s.push_str(prefix);
            s.push_str(text);
            s.push_str(suffix);
            s
        };
        let replace = |text: String, kind: Kind, confidence: f32, reason: Reason| Decision::Replace { text: wrap(&text), kind, confidence, reason };

        let prior = ctx.p_fr_prior.unwrap_or(match ctx.layout {
            Layout::Azerty => p.lang_prior_azerty,
            _ => p.lang_prior_us,
        });
        let mut before = lang::analyse(ctx.before, &self.data.lexicon, p, prior, &self.abbreviations);
        before.next1_id = self.next_word(ctx.after);
        if let Some(el) = elision {
            // (the elision is the previous word now: l' takes the sentence capital and the bigram slot)
            let mut key = [0u8; 16];
            let mut n = 0;
            for ch in el.chars() {
                let ch = if ch == '’' { '\'' } else { token::lower(ch) };
                n += ch.encode_utf8(&mut key[n..]).len();
            }
            *elision_capital = before.sentence_start
                && !before.after_colon
                && !ctx.caps_lock
                && !before.in_code
                && !before.in_quote
                && el.chars().next().is_some_and(|c| c.is_lowercase())
                && !(p.caps_chat_continuation && lang::is_continuation(&before, el.trim_end_matches(['\u{27}', '’'])));
            before.sentence_start = false;
            before.after_newline = false;
            before.prev_is_title = false;
            before.prev_is_determiner = el.len() <= 3;
            before.prev1_id = self.data.lexicon.lookup(&key[..n]);
            before.p_fr = before.p_fr.max(0.6);
        }
        if let Some(t) = trace.as_deref_mut() {
            t.sentence_start = before.sentence_start;
            t.p_fr = before.p_fr;
        }

        // user rules first, exempt from every gate and threshold
        if let Some(r) = self.personal.rule(lower_str) {
            let capital = shape == Casing::Capitalised || (before.sentence_start && !before.after_colon);
            let text = if capital && r.chars().next().is_some_and(|c| c.is_lowercase()) {
                caps::capitalise(&r.chars().collect::<Vec<_>>())
            } else {
                r.to_string()
            };
            return replace(text, Kind::Rule, 1.0, Reason::UserRule);
        }

        // forced casing (iOS!) fires even for protected words
        if let Some(fc) = self.personal.forced_casing(lower_str)
            && let Some(text) = caps::apply_forced_casing(typed_s, fc)
        {
            return replace(text.to_string(), Kind::Caps, 1.0, Reason::ForcedCasing);
        }

        // chat abbreviations and slang typed lower-case (idk, thx, lowkey) and letters stretched
        // for emphasis (sooo, yesss, pleaseee): what the user meant, never respelled or re-cased
        // (in any casing: Lol, Hmmm at a sentence start, LMAO)
        if chat::is_chat_word(lower_str)
            || (self.data.lexicon.lookup(lower_bytes).is_none() && before.p_fr < 0.6 && chat::g_dropped(lower_str))
            || chat::stretch(lower.as_slice(), &|w: &str| self.data.lexicon.lookup_str(w).map(|id| correct::fpm_any(&self.data, id))) == chat::Stretch::Emphasis {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(Gate::Chat);
            }
            return Decision::Leave;
        }

        // explicit capital patterns that the shape gates would otherwise block
        if !ctx.caps_lock {
            if before.p_fr < p.english_i_max_p_fr
                && !before.in_code
                && !before.in_quote
                && !(prefix == "(" && suffix == ")")
                && let Some(fixed) = caps::english_i(core)
            {
                return replace(fixed.to_string(), Kind::Caps, 1.0, Reason::EnglishI);
            }
            if !before.in_code
                && !before.in_quote
                && !self.personal.is_user_or_learned_word(lower_str)
                && !self.personal.in_session_lexicon(lower_str)
                && let Some(fixed) = caps::two_capitals(typed_s, &self.data.lexicon)
            {
                return replace(fixed, Kind::Caps, 0.9, Reason::TwoCapitals);
            }
            // `Im`, `Ive`, `Ill`, `Id` with the capital of I mid-sentence, and the bare forms
            // that are words of their own (ill, id, hell, shell, wed, well, lets): the grammar
            // around them and the word pairs on both sides decide, once the next word is typed
            // (pronoun.rs). A name stays a name: `Jony Ive`, `Mr Ive`, `by Ive`
            let i_capital = shape == Casing::Capitalised && !before.sentence_start && matches!(lower_str, "im" | "ive" | "ill" | "id");
            let bare_word = shape == Casing::Lower && matches!(lower_str, "ill" | "id" | "hell" | "shell" | "wed" | "well" | "lets");
            if (i_capital || bare_word)
                && !before.in_code
                && !before.in_quote
                && before.p_fr < if i_capital { CONTRACTION_MAX_P_FR } else { 0.5 }
                && before.next1_id.is_some()
                && !self.personal.is_user_or_learned_word(lower_str)
                && !self.personal.in_session_lexicon(lower_str)
                && let Some(full) = pronoun::full_form(lower_str)
                && pronoun::read(&self.data, ctx.before, &before, core, suffix, ctx.after) == pronoun::Reading::Contraction
            {
                let text = pronoun::written(full);
                let wants_capital = before.sentence_start && !before.after_colon && !before.in_quote;
                let text = if wants_capital { caps::capitalise(&text.chars().collect::<Vec<_>>()) } else { text };
                return replace(text, Kind::Typo, 0.9, Reason::Contraction);
            }
            // a contraction without its apostrophe (im -> I'm, dont -> don't), in English text,
            // unless the user keeps the bare form (a word of theirs, or reverted this session).
            // A bare form that is no French word (im, cant, wont) is English evidence of its
            // own: only clearly French text stops it (an app where French was typed before
            // starts each message leaning French); one that is (dont) needs English text.
            let not_french = self.data.lexicon.lookup(lower_bytes).is_none_or(|id| self.data.lexicon.lang(id) & lexicon::LANG_FR == 0);
            // (one switching language from one sentence to the next: the running estimate still
            // leans to the last sentence's language, so this one is read alone)
            let english_enough = before.p_fr < p.english_i_max_p_fr || (not_french && (before.p_fr < CONTRACTION_MAX_P_FR || self.sentence_p_fr(ctx.before) < CONTRACTION_MAX_P_FR)) || caps::after_i(ctx.before);
            if english_enough
                && !before.in_code
                && !before.in_quote
                && !before.prev_is_title
                && shape != Casing::Upper
                && !(shape == Casing::Capitalised && !before.sentence_start && (lower_str == "ive" || self.data.lexicon.lookup(lower_bytes).is_some()))
                && let Some(fixed) = caps::contraction(lower_str)
                // (`an im`, `by ive`: a noun or a name where I cannot stand)
                && !(matches!(lower_str, "im" | "ive") && pronoun::read(&self.data, ctx.before, &before, core, suffix, ctx.after) == pronoun::Reading::Other)
                && !self.personal.is_user_or_learned_word(lower_str)
                && !self.personal.in_session_lexicon(lower_str)
            {
                let wants_capital = before.sentence_start && !before.after_colon && !before.in_quote;
                let text = if shape == Casing::Capitalised || wants_capital { caps::capitalise(&fixed.chars().collect::<Vec<_>>()) } else { fixed.to_string() };
                return replace(text, Kind::Typo, 0.95, Reason::Contraction);
            }
            // a possessive without its apostrophe where no -s plural exists (everyones, wifes)
            if shape == Casing::Lower
                && before.p_fr < CONTRACTION_MAX_P_FR
                && !before.in_code
                && self.data.lexicon.lookup(lower_bytes).is_none()
                && let Some(stem) = lower_str.strip_suffix('s')
                && caps::possessive_only(stem)
                && self.data.lexicon.lookup_str(stem).is_some_and(|id| self.data.lexicon.lang(id) & lexicon::LANG_EN != 0)
                && !self.personal.is_user_or_learned_word(lower_str)
                && !self.personal.in_session_lexicon(lower_str)
            {
                return replace(format!("{stem}'s"), Kind::Typo, 0.9, Reason::Contraction);
            }
            // ill -> I'll where only the pronoun fits: the first word of a sentence, or after a
            // comma or a word that a subject follows (ok, yeah, guess, hope, tomorrow…). Anywhere
            // else the sentence check decides with the words after it (I feel ill / ill be there)
            if lower_str == "ill"
                && (before.p_fr < CONTRACTION_MAX_P_FR || self.sentence_p_fr(ctx.before) < CONTRACTION_MAX_P_FR)
                && !before.in_code
                && !before.in_quote
                && shape != Casing::Upper
                && (before.sentence_start || caps::subject_slot(ctx.before))
                // (once the next word is typed, and not where it reads as the adjective:
                // `bereavement, ill health`)
                && before.next1_id.is_some()
                && pronoun::read(&self.data, ctx.before, &before, core, suffix, ctx.after) != pronoun::Reading::Other
                && !self.personal.is_user_or_learned_word(lower_str)
                && !self.personal.in_session_lexicon(lower_str)
            {
                return replace("I'll".to_string(), Kind::Typo, 0.9, Reason::Contraction);
            }
            // a French participle after its auxiliary: il a mange -> mangé, j'ai manger -> mangé
            if !before.in_code
                && !before.in_quote
                && shape == Casing::Lower
                && let Some(f) = participle::find(ctx.before)
                && (before.p_fr >= 0.6 || (before.p_fr >= 0.3 && f.pronoun))
                && let Some(text) = self.participle(lower_str, lower.as_slice(), f)
                && !self.personal.is_user_or_learned_word(lower_str)
                && !self.personal.in_session_lexicon(lower_str)
            {
                return replace(text, Kind::Accent, 0.9, Reason::Participle);
            }
            // and the infinitive after a verb that takes one: je veux passé -> passer
            if !before.in_code
                && !before.in_quote
                && shape == Casing::Lower
                && let Some(verb) = participle::infinitive_slot(ctx.before)
                && (before.p_fr >= 0.6 || (before.p_fr >= 0.3 && verb))
                && let Some(text) = self.infinitive(lower_str, lower.as_slice())
                && !self.personal.is_user_or_learned_word(lower_str)
                && !self.personal.in_session_lexicon(lower_str)
            {
                return replace(text, Kind::Typo, 0.9, Reason::Infinitive);
            }
            if before.p_fr >= 0.55
                && !before.in_code
                && !before.in_quote
                && !before.prev_is_title
                && shape != Casing::Upper
                && !(shape == Casing::Capitalised && !before.sentence_start)
                && self.data.lexicon.lookup(lower_bytes).is_none()
                && let Some(fixed) = caps::french_elision(lower_str)
                && !self.personal.is_user_or_learned_word(lower_str)
                && !self.personal.in_session_lexicon(lower_str)
            {
                let wants_capital = before.sentence_start && !before.after_colon && !before.in_quote;
                let text = if shape == Casing::Capitalised || wants_capital { caps::capitalise(&fixed.chars().collect::<Vec<_>>()) } else { fixed.to_string() };
                return replace(text, Kind::Typo, 0.95, Reason::Contraction);
            }
        } else if let Some(fixed) = caps::caps_lock_slip(typed_s, &self.data.lexicon) {
            return replace(fixed, Kind::Caps, 0.9, Reason::CapsLock);
        }

        // hard gates
        let wants_capital = before.sentence_start && !before.after_colon && !ctx.caps_lock && !(p.caps_chat_continuation && lang::is_continuation(&before, lower_str));
        let shape_gate = gates::shape_gate(typed_s);
        let short_accent_path = shape_gate == Some(Gate::Short) && typed_s.iter().all(|c| c.is_alphabetic()) && before.p_fr >= p.accent_short_min_p_fr;
        if let Some(g) = shape_gate
            && !short_accent_path
        {
            // (a short word or a contraction is never respelled, but "it" and "you're" still
            // take their sentence capital when the lexicon knows them)
            if matches!(g, Gate::Short | Gate::InnerApostrophe) && wants_capital && shape == Casing::Lower && !before.in_code && !before.in_quote && self.data.lexicon.lookup(lower_bytes).is_some() {
                return replace(caps::capitalise(typed_s), Kind::Caps, 0.9, Reason::SentenceStart);
            }
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(g);
            }
            return Decision::Leave;
        }
        // a hyphenated compound whose parts are all words is a word (deux-là, well-known)
        if core.contains('-') && core.split('-').all(|part| !part.is_empty() && self.data.lexicon.lookup_str(&part.chars().map(token::lower).collect::<String>()).is_some()) {
            if let Some(t) = trace.as_deref_mut() {
                t.known = true;
            }
            if wants_capital && shape == Casing::Lower {
                return replace(caps::capitalise(typed_s), Kind::Caps, 0.9, Reason::SentenceStart);
            }
            return Decision::Leave;
        }
        if let Some(g) = gates::context_gate(&before) {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(g);
            }
            return Decision::Leave;
        }
        if let Some(g) = gates::lexicon_gate(lower.as_slice(), lower_str, ctx, &self.personal, ctx.window_words, p) {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(g);
            }
            return Decision::Leave;
        }
        if self.data.corpus.for_each(token::hash_chars(lower.as_slice()), |_| {}) > 0 {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(Gate::CorpusWord);
            }
            return Decision::Leave;
        }

        // known word: casing only
        let known = self.data.lexicon.lookup(lower_bytes);
        // a capital the user typed where no sentence starts marks a name: never respelled
        if known.is_none() && shape == Casing::Capitalised && !before.sentence_start {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(Gate::CapitalMidSentence);
            }
            return Decision::Leave;
        }
        if let Some(t) = trace.as_deref_mut() {
            t.known = known.is_some();
        }
        if let Some(id) = known {
            // cross-language accent repair: "c'est ca" -> "ça" although "ca" is English
            if shape != Casing::Upper
                && let Some((sib, confidence)) = self.accent_cross(id, &lower, shape, &before)
            {
                let form = self.data.lexicon.form(sib);
                let text = if shape == Casing::Capitalised || wants_capital { caps::capitalise(&form.chars().collect::<Vec<_>>()) } else { form.to_string() };
                if let Some(t) = trace.as_deref_mut() {
                    t.verdict = Some(Verdict::Applied);
                }
                return replace(text, Kind::Accent, confidence, Reason::AccentCross);
            }
            if ctx.caps_lock || shape != Casing::Lower {
                return Decision::Leave;
            }
            let flags = self.data.lexicon.flags(id);
            // a short word that is only a name or an acronym (ADN, Amd) typed in lower case one
            // slip from a very common word that fits after the previous one: adn -> and
            if flags & FLAG_CASED != 0
                && flags & FLAG_FR_LOWER == 0
                && lower.len() <= 4
                && before.p_fr < 0.6
                && let Some(w) = self.cased_slip(lower.as_slice(), &before, ctx.layout)
            {
                if let Some(t) = trace.as_deref_mut() {
                    t.verdict = Some(Verdict::Applied);
                }
                let text = if wants_capital { caps::capitalise(&w.chars().collect::<Vec<_>>()) } else { w };
                return replace(text, Kind::Typo, 0.85, Reason::Distance1);
            }
            // a real word one slip from the word both neighbours want (read-ahead only); a bare
            // contraction (wed, hell) is pronoun.rs's: `wed love` is not `we love`
            if !before.in_code
                && pronoun::full_form(lower_str).is_none()
                && let Some(f) = realword::check(&self.data, p, self.kb(ctx.layout), id, lower.as_slice(), &before)
            {
                if let Some(t) = trace.as_deref_mut() {
                    t.verdict = Some(Verdict::Applied);
                }
                let form = self.data.lexicon.form(f.id);
                let text = if wants_capital { caps::capitalise(&form.chars().collect::<Vec<_>>()) } else { form.to_string() };
                return replace(text, Kind::Typo, 0.8, Reason::RealWord);
            }
            if wants_capital {
                return replace(caps::capitalise(typed_s), Kind::Caps, 0.9, Reason::SentenceStart);
            }
            if p.recase_dictionary_proper
                && flags & FLAG_CASED != 0
                && flags & FLAG_FR_LOWER == 0
                && self.data.lexicon.fpm(id) >= p.recase_min_fpm
                && let Some(cased) = self.data.lexicon.cased_form(id)
            {
                return replace(cased.to_string(), Kind::Caps, 0.7, Reason::DictionaryCasing);
            }
            return Decision::Leave;
        }

        // unknown word
        let session_seen = self.personal.session_sightings(lower_str);
        if session_seen >= p.session_seen_gate {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(Gate::SessionWord);
            }
            return Decision::Leave;
        }
        // already typed and kept earlier in this text (a name, a brand, a word of the trade):
        // the user meant it
        if p.seen_in_text_gate && typed_s.len() >= 3 && seen_in_text(ctx.before, lower_str) {
            if let Some(t) = trace.as_deref_mut() {
                t.gate = Some(Gate::WindowWord);
            }
            return Decision::Leave;
        }
        let scorer = Scorer { data: &self.data, params: p, kb: self.kb(ctx.layout), personal: &self.personal, now: self.now };
        let mut cands: Cands = Cands::new();
        scorer.candidates(lower.as_slice(), lower_str, &before, !short_accent_path, shape == Casing::Lower || (shape == Casing::Capitalised && before.sentence_start), &mut cands);
        let n_accent = cands.iter().filter(|c| c.src == Src::Accent).count();
        let lid = self.data.lid.score(lower.as_slice());
        let sig = correct::signals(p, typed_s, lower.as_slice(), shape, &before, ctx.stats.map(|s| s.confident()), session_seen, ctx.window_words, lid, &cands);
        let protect = sig.protect(p);
        let letters = typed_s.iter().filter(|c| c.is_alphabetic()).count();
        let (verdict, chosen) = correct::decide(p, &self.data, self.kb(ctx.layout), &self.personal, lower_str, letters, shape == Casing::Capitalised, &before, &cands, protect, n_accent);
        if let Some(t) = trace {
            t.protect = protect;
            t.tau = p.tau_base + p.k_protect * protect;
            t.verdict = Some(verdict);
            t.signals = Some(sig);
            t.candidates = cands
                .iter()
                .map(|c| {
                    let mut s = self.data.lexicon.form(c.id).to_string();
                    if let Some(b) = c.id2 {
                        s.push(' ');
                        s.push_str(self.data.lexicon.form(b));
                    }
                    (s, c.dist, c.gain, c.src)
                })
                .collect();
        }
        if let Some((i, confidence)) = chosen {
            let c = &cands[i];
            let mut text = String::with_capacity(core.len() + 8);
            let fixed_lower = self.data.lexicon.form(c.id);
            let (kind, reason) = match c.src {
                Src::Split => (Kind::Split, Reason::MissingSpace),
                Src::Accent => (Kind::Accent, Reason::AccentSkeleton),
                Src::Doubled => (Kind::Typo, Reason::DoubledLetter),
                Src::SymSpell if c.align.accents_only => (Kind::Accent, Reason::AccentSkeleton),
                Src::SymSpell if c.dist >= 3 => (Kind::Typo, Reason::Distance3),
                Src::SymSpell if c.dist >= 2 => (Kind::Typo, Reason::Distance2),
                Src::SymSpell => (Kind::Typo, Reason::Distance1),
            };
            // casing: the user's forced casing, the dictionary casing, else the typed shape
            if let Some(fc) = self.personal.forced_casing(fixed_lower) {
                text.push_str(fc);
            } else if let Some(cased) = self.data.lexicon.cased_form(c.id) {
                text.push_str(cased);
            } else if shape == Casing::Capitalised || wants_capital {
                text.push_str(&caps::capitalise(&fixed_lower.chars().collect::<Vec<_>>()));
            } else {
                text.push_str(fixed_lower);
            }
            if let Some(b) = c.id2 {
                text.push(' ');
                text.push_str(self.data.lexicon.form(b));
            }
            return replace(text, kind, confidence, reason);
        }
        // no correction: an unknown lowercase word still gets its sentence capital
        if wants_capital && shape == Casing::Lower && p.caps_unknown_at_sentence_start && typed_s.iter().all(|c| c.is_alphabetic()) {
            return replace(caps::capitalise(typed_s), Kind::Caps, 0.6, Reason::SentenceStart);
        }
        Decision::Leave
    }
}

/// `lower` (lower-case) stands as a whole word in `text`, whatever its case.
fn seen_in_text(text: &str, lower: &str) -> bool {
    if text.len() < lower.len() {
        return false;
    }
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’' | '-' | '_');
    text.split(|c: char| !is_word(c)).any(|w| w.len() == lower.len() && w.to_lowercase() == lower)
}

