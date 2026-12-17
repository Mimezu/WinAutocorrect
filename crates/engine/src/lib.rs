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
pub mod pair;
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

/// One way to read a pair of words with its space moved (`pair.rs`), and what speaks for it.
#[derive(Clone, Debug)]
pub struct ShiftReading {
    pub shift: pair::Shift,
    pub first: String,
    pub second: String,
    /// ln P of the new pair after the word before.
    pub new: f32,
    /// ln P of the pair as typed, unknown words read as the engine would fix them.
    pub old: f32,
    /// The same for the best pair with the space left where it is and every unknown word respelled
    /// by one letter, each at what its typo costs (`ofr it` is "for it" before it is "of rit").
    pub respelled: f32,
    /// Typed words the dictionary does not know, and how many of them the engine can fix alone.
    pub unknown: u8,
    pub fixable: u8,
    /// Times the corpora saw the new pair, and the pair as typed.
    pub seen_new: u32,
    pub seen_old: u32,
    /// Times they saw the word before with the new first word, and with the typed one.
    pub before_new: u32,
    pub before_old: u32,
    /// Frequency per million of the rarest new word.
    pub rarest: f32,
    /// A new word got its accents back (`un eecole` -> une école).
    pub accents: bool,
    /// Where the pair starts: a sentence, for its capital.
    pub sentence_start: bool,
    /// A typed word starts or ends with an apostrophe (`pasd 'effet`).
    pub mark: bool,
    /// The letter that moves is typed twice in the word it leaves (`thatt he`).
    pub doubled: bool,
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
        // (`ca m'a`: the pair the corpora count is `ça m'`)
        self.data.lexicon.lookup_str(&w).or_else(|| self.data.lexicon.lookup_str(&w[..=w.find('\'')?]))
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

    /// ln P of the best reading of `a b` whose unknown words are one letter from a real one;
    /// `real`: both exist, and one of them is (`quel es` is "quel est").
    fn respelled(&self, a: &str, b: &str, prev: Option<u32>, p_fr: f32, real: bool, kb: &KeyboardModel) -> f32 {
        // (each word with what its one edit costs on the keyboard; `None`: as typed)
        type Near = smallvec::SmallVec<[(pair::Unit, Option<f32>); 16]>;
        let words = |w: &str| -> Near {
            let own = pair::unit(&self.data, w);
            if let Some(u) = own
                && !real
            {
                return smallvec::smallvec![(u, None)];
            }
            let mut near: Near = smallvec::SmallVec::new();
            let extra = Some(self.params.cost_insert);
            let missing = Some(self.params.cost_delete);
            if let Some(at) = w.find('\'')
                && lang::elided_tail(w).is_none()
            {
                // (`ss'est`: the elision itself has a letter too many)
                for (i, c) in w[..at].char_indices() {
                    near.extend(pair::unit(&self.data, &format!("{}{}", &w[..i], &w[i + c.len_utf8()..])).map(|u| (u, extra)));
                }
            }
            if w.chars().count() == 1 {
                // (`e ton`: le ton, te, et, ... before "et on")
                for c in ('a'..='z').chain(['é', 'è', 'à', 'ù']) {
                    near.extend([format!("{c}{w}"), format!("{w}{c}")].iter().filter_map(|t| self.data.lexicon.lookup_str(t)).filter(|&id| correct::fpm_any(&self.data, id) >= 50.0).map(|id| (pair::Unit { first: id, last: id }, missing)));
                }
            }
            let tail = lang::elided_tail(w).unwrap_or(w);
            let head = self.data.lexicon.lookup_str(&w[..w.len() - tail.len()]);
            let lc: Vec<char> = tail.chars().collect();
            let mut hits = smallvec::SmallVec::new();
            self.data.symspell.candidates(&self.data.lexicon, &lc, 1, &mut hits);
            hits.sort_by(|x, y| correct::fpm_any(&self.data, y.0).total_cmp(&correct::fpm_any(&self.data, x.0)));
            near.extend(own.map(|u| (u, None)));
            near.extend(hits.iter().take(24).map(|h| {
                let form: smallvec::SmallVec<[char; 32]> = self.data.lexicon.form(h.0).chars().collect();
                (pair::Unit { first: head.unwrap_or(h.0), last: h.0 }, Some(kb.align(&form, &lc).cost))
            }));
            near
        };
        let (xs, ys) = (words(a), words(b));
        let typo = |c: &Option<f32>| c.map_or(0.0, |c| self.params.ps_typo + self.params.ps_typo_key * c);
        let mut best = f32::NEG_INFINITY;
        for (x, cx) in &xs {
            let px = pair::unit_logp(&self.data, &self.params, *x, prev, p_fr);
            for (y, cy) in &ys {
                if real && cx.is_some() == cy.is_some() {
                    continue;
                }
                best = best.max(px + pair::unit_logp(&self.data, &self.params, *y, Some(x.last), p_fr) - typo(cx) - typo(cy));
            }
        }
        // (`abou this`: the two words share a letter that was typed once)
        let shared = |x: String, y: String| pair::unit(&self.data, &x).zip(pair::unit(&self.data, &y));
        let one = [
            b.chars().next().and_then(|c| shared(format!("{a}{c}"), b.to_string())),
            a.chars().next_back().and_then(|c| shared(a.to_string(), format!("{c}{b}"))),
        ];
        for (x, y) in one.into_iter().flatten() {
            best = best.max(pair::unit_logp(&self.data, &self.params, x, prev, p_fr) + pair::unit_logp(&self.data, &self.params, y, Some(x.last), p_fr) - self.params.ps_shared);
        }
        best
    }

    /// Decide two words together (`pair.rs`): `first`, the space, and `ctx.typed`, both as typed;
    /// `ctx.before` is the text before `first`. A replacement covers both words.
    pub fn decide_pair(&self, ctx: &Context, first: &str) -> Decision {
        if !self.params.pairs || first.is_empty() || ctx.typed.is_empty() || gates::field_gate(ctx.field).is_some() {
            return Decision::Leave;
        }
        // (`first` must be a whole word: not the tail of a path, a mention, an address)
        if ctx.before.chars().next_back().is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | '"' | '«' | '“' | '…')) {
            return Decision::Leave;
        }
        // (the space first: `allé a uclub` is "au club", not "à club")
        let d = self.shift_pair(ctx, first);
        if d.is_replace() { d } else { self.grave_pair(ctx, first) }
    }

    /// The user's own word, or one they keep typing: no pair takes it apart.
    fn is_theirs(&self, lower: &str, ctx: &Context) -> bool {
        self.personal.is_user_or_learned_word(lower)
            || self.personal.in_session_lexicon(lower)
            || self.personal.rule(lower).is_some()
            || ctx.app.is_some_and(|a| self.personal.in_app_lexicon(lower, a, &self.params))
            || (self.data.lexicon.lookup_str(lower).is_none() && self.personal.session_sightings(lower) >= 2)
    }

    fn shift_pair(&self, ctx: &Context, first: &str) -> Decision {
        let p = &self.params;
        let low = |w: &str| -> String { w.chars().map(|c| if c == '’' { '\'' } else { lower(c) }).collect() };
        let best = self.shift_readings(ctx, first, false).into_iter().map(|r| (self.shift_odds(&r, first, ctx.typed) - p.ps_min[(r.unknown as usize).min(2)], r)).filter(|(z, _)| *z >= 0.0).max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((margin, r)) = best else { return Decision::Leave };
        let proper = |w: &str, flags: u8| {
            let l = low(w);
            let of = l.strip_suffix("'s").unwrap_or(&l);
            self.data.lexicon.lookup_str(of).is_some_and(|id| self.data.lexicon.flags(id) & flags != 0)
                || matches!(self.decide(&Context { before: "with ", typed: of, after: "", stats: None, ..*ctx }), Decision::Replace { kind: Kind::Caps, .. })
        };
        // (a name the dictionary knows, typed with its capital, stays whole: `Tom e`, `Dan set`)
        let named = |w: &str| w.chars().count() > 1 && w.chars().next().is_some_and(char::is_uppercase) && proper(w, FLAG_CASED);
        // (but for a rare one that opens a sentence before a word nobody knows: `Wh ydo`, `Ila ttend`)
        let opens = r.sentence_start || ctx.before.trim_end().ends_with(['«', '"', '“', '(']);
        let rare = || r.unknown > 0 && margin >= p.ps_named && (r.mark || r.first == "I" || opens && self.data.lexicon.lookup_str(&low(first)).is_none_or(|id| correct::fpm_any(&self.data, id) < 10.0));
        if named(ctx.typed) || (named(first) && !rare()) {
            return Decision::Leave;
        }
        // (a capital inside a sentence starts a name on both readings: `que Tom eet` is not "To meet")
        if first != "I" && !opens && first.chars().next().is_some_and(char::is_uppercase) && r.first != "I" && (!proper(&r.first, FLAG_CASED | lexicon::FLAG_PROPER) || self.data.lexicon.lookup_str(&low(&r.first)).is_some_and(|id| correct::fpm_any(&self.data, id) >= 1000.0)) {
            return Decision::Leave;
        }
        let (a, b) = (low(first), low(ctx.typed));
        if r.unknown == 0 && pair::breaks_participle(&self.data, ctx.before, &a, &low(&r.first)) {
            return Decision::Leave;
        }
        if self.is_theirs(&a, ctx) || self.is_theirs(&b, ctx) || self.personal.pair_suppressed(&format!("{a} {b}"), &format!("{} {}", low(&r.first), low(&r.second)), p) {
            return Decision::Leave;
        }
        // the capitals the new words are due (a sentence start, I, a proper name)
        let cased = |before: &str, w: &str| match self.decide(&Context { before, typed: w, after: "", stats: None, ..*ctx }) {
            Decision::Replace { text, kind: Kind::Caps, .. } => text,
            _ => w.to_string(),
        };
        // (an acronym is no half of a slip: `I'm nol an` is not "no LAN")
        let acronym = |w: &str, c: &str| c.chars().filter(|c| c.is_uppercase()).count() > 1 && !w.chars().any(char::is_uppercase);
        let x = cased(ctx.before, &r.first);
        let y = cased(&format!("{}{x} ", ctx.before), &r.second);
        if acronym(&r.first, &x) || acronym(&r.second, &y) {
            return Decision::Leave;
        }
        Decision::Replace { text: format!("{x} {y}"), kind: Kind::Typo, confidence: 0.9, reason: Reason::SpaceShift }
    }

    /// ln odds that a reading is what was meant: a logistic per number of unknown typed words,
    /// fitted by tools/eval/fit_pair.py on sentences with moved spaces against the same sentences
    /// as they are and with ordinary typos (`slip-bench dump`).
    pub fn shift_odds(&self, r: &ShiftReading, a: &str, b: &str) -> f32 {
        let p = &self.params;
        let x = pair::features(r, a, b);
        let w = &p.ps_weights[(r.unknown as usize).min(2)];
        x.iter().zip(w).map(|(x, w)| x * w).sum::<f32>() - if r.accents { p.ps_accents } else { 0.0 }
    }

    /// `a` / `à` in French, from the words on both sides.
    fn grave_pair(&self, ctx: &Context, first: &str) -> Decision {
        let p = &self.params;
        let to_grave = match first {
            "a" => true,
            "à" => false,
            _ => return Decision::Leave,
        };
        if !ctx.typed.chars().next().is_some_and(char::is_alphabetic) || ctx.before.trim().is_empty() {
            return Decision::Leave;
        }
        // the clause so far, its words in lower case
        let clause: smallvec::SmallVec<[String; 16]> =
            ctx.before.rsplit(['.', '!', '?', ';', ':', ',', '\n', '…', '«', '"', '(']).next().unwrap_or("").split_whitespace().map(|w| w.chars().map(|c| if c == '’' { '\'' } else { lower(c) }).collect()).collect();
        let word = |back: usize| clause.len().checked_sub(back).and_then(|i| clause.get(i)).map_or("", |w| w.as_str());
        let last = word(1);
        // (il, on, y, a sentence's elle: a subject and its verb, never the preposition)
        let subject = matches!(last, "il" | "on" | "y" | "qu'il" | "qu'on" | "s'il" | "lorsqu'il" | "puisqu'il") || (last == "elle" && clause.len() == 1);
        // the second word as the engine corrects it: `c'est a vior`, `il à mange`
        let now = if to_grave || !subject { first } else { "a" };
        let own = self.decide(&Context { before: &format!("{}{now} ", ctx.before), ..*ctx });
        let (next, kind, confidence) = match &own {
            Decision::Replace { text, kind, confidence, .. } if !text.contains(' ') => (text.as_str(), *kind, *confidence),
            Decision::Replace { .. } => return Decision::Leave,
            Decision::Leave => (ctx.typed, Kind::Accent, 0.9),
        };
        let mut next = next.to_string();
        let Some((e, fr_before, p_fr)) = self.a_grave(&Context { typed: &next, ..*ctx }) else { return Decision::Leave };
        let odds = e.left + e.right;
        // (the whole clause: has it its verb yet?)
        let fitted: f32 = self.grave_features(ctx.before, &next).iter().zip(&p.ag_weights).map(|(x, w)| x * w).sum();
        let holds = if to_grave {
            // `quel âge a madame`, `combien de pièces a leur maison`: a verb and its subject
            let asks = clause.iter().any(|w| matches!(w.as_str(), "quel" | "quelle" | "quels" | "quelles" | "combien") || w.ends_with("'combien"));
            // `ce que tu fais a du sens`: the verb of the clause around
            let relative = clause.iter().any(|w| matches!(w.as_str(), "que" | "dont" | "où" | "comment" | "qui") || w.starts_with("qu'"));
            let after = e.right >= p.ag_right && e.left > -2.5 && e.seen_right >= 20 && !asks;
            let before = e.seen_left >= 30 && !asks && !relative && ((e.left >= p.ag_left && e.right >= 2.0) || (e.left >= p.ag_left + 1.2 && e.right > -0.5));
            // `je pense a toi`: a pronoun has its verb already, so `a` is no second one
            let verb = matches!(word(2), "je" | "tu" | "il" | "ils" | "on") || last.starts_with("j'") || (clause.len() == 2 && matches!(word(2), "nous" | "vous" | "elle" | "elles"));
            let second_verb = verb && !matches!(last, "aussi" | "même" | "seul" | "seule" | "tous" | "toutes" | "deux" | "non") && !asks && !relative && e.left >= 1.0 && e.right >= 0.5 && e.seen_right >= 20;
            let fixed = last == "tout" && next == "fait";
            // (what a subject may well have: `la Chine a Taïwan`, `elle aussi a ses raisons`)
            let name = e.left < 2.0 && (ctx.typed.chars().next().is_some_and(char::is_uppercase) || matches!(next.as_str(), "son" | "sa" | "ses" | "leur" | "leurs"));
            // (`l'un de nous a tort`, `elle aussi a ses raisons`: what one has, whatever the rest says)
            let has = e.left < 3.0 && matches!(next.as_str(), "tort" | "raison" | "besoin" | "envie" | "peur" | "faim" | "soif" | "froid" | "chaud" | "mal" | "honte" | "hâte" | "lieu" | "différents" | "différentes" | "plusieurs" | "son" | "sa" | "ses" | "leur" | "leurs");
            // (`fermer a porte`: la porte; a word nobody knows says nothing)
            let id = self.data.lexicon.lookup_str(&next.chars().map(lower).collect::<String>());
            let capital = ctx.typed.chars().next().is_some_and(char::is_uppercase);
            let lost_letter = !capital && pair::unit(&self.data, &next.replace('’', "'").to_lowercase()).is_none() || id.is_some_and(|id| pair::missing_letter(&self.data, id) >= p.ag_rival);
            p_fr >= 0.6 && fr_before >= 0.4 && !subject && !lost_letter && (fixed || second_verb || (fitted >= p.ag_to_grave && !asks && !has && p_fr >= 0.75 && fr_before >= 0.5) || !name && (after || before))
        } else {
            let participle = next.ends_with('é') || matches!(next.as_str(), "eu" | "fait" | "dit" | "mis" | "pris" | "pu" | "su" | "dû" | "vu" | "voulu" | "besoin");
            let both = e.seen_right >= 20 && ((e.right <= -2.0 && e.left <= -1.0 && odds <= -4.5) || (participle && e.right <= -4.0 && e.left <= 1.0 && odds <= -4.0)) && (participle || next != "pas");
            // (the accent itself was typed: French, whatever little text there is)
            p_fr >= 0.3 && (both || (fitted <= -p.ag_to_verb && next != "pas") || (subject && e.right <= 1.2 && e.seen_right >= 100))
        };
        if !holds {
            return Decision::Leave;
        }
        let other = if to_grave { "à" } else { "a" };
        if to_grave {
            // (judged with what `a` makes of the next word, written with what `à` does:
            // `a s'échapper` is a participle's place, `à s'échapper` is not)
            next = match self.decide(&Context { before: &format!("{}à ", ctx.before), ..*ctx }) {
                Decision::Replace { text, .. } => text,
                Decision::Leave => ctx.typed.to_string(),
            };
        }
        let low = |w: &str| -> String { w.chars().map(lower).collect() };
        let (was, new) = (format!("{first} {}", ctx.typed), format!("{other} {next}"));
        if self.personal.pair_suppressed(&low(&was), &low(&new), p) {
            return Decision::Leave;
        }
        Decision::Replace { text: new, kind: if kind == Kind::Caps { Kind::Accent } else { kind }, confidence, reason: Reason::AGrave }
    }

    /// `pair::grave_features` of the text before an `a` / `à` and the word after it.
    pub fn grave_features(&self, before: &str, next: &str) -> [f32; pair::GRAVE_FEATURES.len()] {
        let tail = before.rsplit(['.', '!', '?', ';', ':', ',', '\n', '…', '«', '"', '(']).next().unwrap_or("");
        let low: String = tail.chars().map(|c| if c == '’' { '\'' } else { lower(c) }).collect();
        // (elisions apart: `j'ai` is j' and ai; `aujourd'hui` and `quelqu'un` stay whole)
        let mut clause: smallvec::SmallVec<[&str; 24]> = smallvec::SmallVec::new();
        for w in low.split_whitespace() {
            match lang::elided_tail(w) {
                Some(t) if self.data.lexicon.lookup_str(w).is_none() => clause.extend([&w[..w.len() - t.len()], t]),
                // (`arrives-tu`: arrives, -tu)
                _ => match w.find('-').filter(|&i| i > 0 && matches!(&w[i + 1..], "je" | "tu" | "il" | "elle" | "on" | "nous" | "vous" | "ils" | "elles" | "t-il" | "t-elle" | "t-on" | "moi" | "toi" | "le" | "la" | "les" | "lui" | "leur" | "ce")) {
                    Some(i) => clause.extend([&w[..i], &w[i..]]),
                    None => clause.push(w),
                },
            }
        }
        let words = tail.split_whitespace().count();
        let capital = words > 1 && tail.split_whitespace().next_back().is_some_and(|w| w.chars().next().is_some_and(char::is_uppercase))
            || words == 1 && clause.last().is_some_and(|w| self.data.lexicon.lookup_str(w).is_none_or(|id| self.data.lexicon.flags(id) & (FLAG_CASED | lexicon::FLAG_PROPER) != 0));
        let low_next: String = next.chars().map(|c| if c == '’' { '\'' } else { lower(c) }).collect();
        pair::grave_features(&self.data, &clause, capital, low_next.split('-').next().unwrap_or(""), next.chars().next().is_some_and(char::is_uppercase))
    }

    /// What speaks for `à` or `a` before `ctx.typed` (the word after it), `ctx.before` being the
    /// text before the `a`; with P(French) of that text, without and with the word after.
    pub fn a_grave(&self, ctx: &Context) -> Option<(pair::AGrave, f32, f32)> {
        let p = &self.params;
        let prior = ctx.p_fr_prior.unwrap_or(match ctx.layout {
            Layout::Azerty => p.lang_prior_azerty,
            _ => p.lang_prior_us,
        });
        let bf = lang::analyse(ctx.before, &self.data.lexicon, p, prior, &self.abbreviations);
        if bf.in_code || bf.in_quote {
            return None;
        }
        let low: String = ctx.typed.chars().map(|c| if c == '’' { '\'' } else { lower(c) }).collect();
        let next = pair::unit(&self.data, low.split('-').next().unwrap_or(""));
        let ev = pair::a_grave(&self.data, bf.prev1_id, next.map(|u| u.first))?;
        let p_fr = lang::analyse(&format!("{}{} ", ctx.before, ctx.typed), &self.data.lexicon, p, prior, &self.abbreviations).p_fr;
        Some((ev, bf.p_fr, p_fr))
    }

    /// Every reading of `first` + `ctx.typed` with the space moved one letter, when all its words
    /// exist. `ctx.before` is the text before `first`. Not `all`: without those that cannot win,
    /// whatever an ordinary typo would explain.
    pub fn shift_readings(&self, ctx: &Context, first: &str, all: bool) -> smallvec::SmallVec<[ShiftReading; 2]> {
        let mut out = smallvec::SmallVec::new();
        let p = &self.params;
        // (letters, with an apostrophe inside at most: `'em` and `dogs'` are not slips)
        let mark = |c: char| matches!(c, '\'' | '’');
        let plain = |w: &str| w.chars().all(|c| c.is_alphabetic() || mark(c)) && w.chars().any(char::is_alphabetic);
        let edge_mark = [first, ctx.typed].iter().any(|w| w.starts_with(mark) || w.ends_with(mark));
        let caps = |w: &str| w.chars().count() > 1 && !w.chars().any(char::is_lowercase);
        if caps(first) != caps(ctx.typed) && (caps(first) || caps(ctx.typed)) && first.chars().count() > 1 && ctx.typed.chars().count() > 1 {
            return out;
        }
        let (a, b): (Vec<char>, Vec<char>) = (first.chars().collect(), ctx.typed.chars().collect());
        if a.is_empty() || b.is_empty() || a.len() + b.len() < 3 || a.len().max(b.len()) >= MAX_WORD || !plain(first) || !plain(ctx.typed) {
            return out;
        }
        let low = |w: &[char]| -> String { w.iter().map(|&c| if c == '’' { '\'' } else { lower(c) }).collect() };
        let mut before: Option<(lang::Before, f32)> = None;
        for (shift, x, y) in pair::shifts(&a, &b) {
            // (the capitals must still look like someone's typing: `a Nguyen` is not `aN guyen`)
            let shape_ok = |w: &[char]| w.len() == 1 || w[1..].iter().all(|c| !c.is_uppercase()) || w.iter().all(|c| !c.is_lowercase());
            if !shape_ok(&x) || !shape_ok(&y) {
                continue;
            }
            let (xl, yl) = (low(&x), low(&y));
            let mut accents = false;
            let mut known = |w: &str, cs: &[char]| -> Option<(String, pair::Unit)> {
                if let Some(u) = pair::unit(&self.data, w) {
                    return Some((cs.iter().collect(), u));
                }
                // (`eecole`: the one word these letters can be once accented)
                let lc: Vec<char> = w.chars().collect();
                let mut ids: smallvec::SmallVec<[u32; 8]> = smallvec::SmallVec::new();
                if lc.len() < 3 || lc.contains(&'\'') {
                    return None;
                }
                self.data.accent.candidates(&self.data.lexicon, &lc, &mut ids);
                let id = ids.iter().copied().max_by(|&i, &j| correct::fpm_any(&self.data, i).total_cmp(&correct::fpm_any(&self.data, j)))?;
                accents = true;
                let form: Vec<char> = self.data.lexicon.form(id).chars().collect();
                let text = if cs[0].is_uppercase() { caps::capitalise(&form) } else { form.iter().collect() };
                Some((text, pair::Unit { first: id, last: id }))
            };
            let (Some((xt, xu)), Some((yt, yu))) = (known(&xl, &x), known(&yl, &y)) else { continue };
            // (`the Cossacks' sun`, and two acronyms side by side)
            if xl.ends_with("s's") || (caps(first) && caps(ctx.typed) && pair::rarest_fpm(&self.data, xu).min(pair::rarest_fpm(&self.data, yu)) < 5.0) {
                continue;
            }
            let (bf, old_fr) = before.get_or_insert_with(|| {
                let prior = ctx.p_fr_prior.unwrap_or(match ctx.layout {
                    Layout::Azerty => p.lang_prior_azerty,
                    _ => p.lang_prior_us,
                });
                let bf = lang::analyse(ctx.before, &self.data.lexicon, p, prior, &self.abbreviations);
                let typed = format!("{}{} {} ", ctx.before, first, ctx.typed);
                let fr = lang::analyse(&typed, &self.data.lexicon, p, prior, &self.abbreviations).p_fr;
                (bf, fr)
            });
            if bf.in_code || bf.in_quote {
                return out;
            }
            let prior = ctx.p_fr_prior.unwrap_or(match ctx.layout {
                Layout::Azerty => p.lang_prior_azerty,
                _ => p.lang_prior_us,
            });
            let new_fr = lang::analyse(&format!("{}{xt} {yt} ", ctx.before), &self.data.lexicon, p, prior, &self.abbreviations).p_fr;
            let new = pair::unit_logp(&self.data, p, xu, bf.prev1_id, new_fr) + pair::unit_logp(&self.data, p, yu, Some(xu.last), new_fr);
            // as typed: each word known, or what the engine makes of it alone, or nothing at all
            let (mut unknown, mut fixable, mut old) = (0u8, 0u8, 0.0f32);
            let kb = self.kb(ctx.layout);
            let mut read = |w: &[char], before_w: &str, prev: Option<u32>| -> Option<pair::Unit> {
                let l = low(w);
                let u = match pair::unit(&self.data, &l) {
                    Some(u) => Some(u),
                    None => {
                        unknown += 1;
                        let text: String = w.iter().collect();
                        let fix = self.decide(&Context { before: before_w, typed: &text, after: "", ..*ctx });
                        let u = match &fix {
                            Decision::Replace { text, kind, .. } if *kind != Kind::Caps => {
                                let t: Vec<char> = text.chars().collect();
                                old -= if *kind == Kind::Accent { p.ps_accent } else { p.ps_typo + p.ps_typo_key * kb.align(&t, w).cost };
                                // (a word split in two counts by its first half)
                                let t = low(&t);
                                pair::unit(&self.data, t.split(' ').next().unwrap_or(""))
                            }
                            _ => None,
                        };
                        fixable += u.is_some() as u8;
                        u
                    }
                };
                old += u.map_or(0.0, |u| pair::unit_logp(&self.data, p, u, prev, *old_fr));
                u
            };
            let ua = read(&a, ctx.before, bf.prev1_id);
            let ub = read(&b, &format!("{}{} ", ctx.before, first), ua.map(|u| u.last));
            let (al, bl) = (low(&a), low(&b));
            // (two real words are judged in the language of the text as typed: `tu as bu ta`
            // reads "but a" only in English)
            let new = if unknown == 0 { new.min(pair::unit_logp(&self.data, p, xu, bf.prev1_id, *old_fr) + pair::unit_logp(&self.data, p, yu, Some(xu.last), *old_fr)) } else { new };
            let mut reading = ShiftReading {
                shift,
                // (two real words: seen in the language of the text, not in the other one)
                seen_new: match *old_fr {
                    f if unknown == 0 && f > 0.6 => self.data.lm_fr.bigram_count(xu.last, yu.first),
                    f if unknown == 0 && f < 0.4 => self.data.lm_en.bigram_count(xu.last, yu.first),
                    _ => pair::seen(&self.data, xu, yu),
                },
                seen_old: match (ua, ub) {
                    (Some(x), Some(y)) => pair::seen(&self.data, x, y),
                    _ => 0,
                },
                before_new: bf.prev1_id.map_or(0, |b| pair::seen(&self.data, pair::Unit { first: b, last: b }, xu)),
                before_old: bf.prev1_id.zip(ua).map_or(0, |(b, u)| pair::seen(&self.data, pair::Unit { first: b, last: b }, u)),
                rarest: pair::rarest_fpm(&self.data, xu).min(pair::rarest_fpm(&self.data, yu)),
                first: xt,
                second: yt,
                new,
                old,
                respelled: f32::NEG_INFINITY,
                unknown,
                fixable,
                accents,
                sentence_start: bf.sentence_start,
                mark: edge_mark,
                doubled: match shift {
                    pair::Shift::Early => b.len() > 1 && lower(b[0]) == lower(b[1]),
                    pair::Shift::Late => a.len() > 1 && lower(a[a.len() - 1]) == lower(a[a.len() - 2]),
                },
            };
            // (the costly part last: most pairs are out already)
            if all || self.shift_odds(&reading, first, ctx.typed) >= p.ps_min[(unknown as usize).min(2)] {
                reading.respelled = self.respelled(&al, &bl, bf.prev1_id, *old_fr, unknown == 0, kb);
                out.push(reading);
            }
        }
        out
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
    fn accent_cross(&self, id: u32, lower: &Chars, shape: Casing, before: &lang::Before, ctx: &Context) -> Option<(u32, f32)> {
        let p = &self.params;
        if !p.accent_cross {
            return None;
        }
        // (a capital mid-sentence is a name: Resonance stays Resonance)
        if !(shape == Casing::Lower || (shape == Casing::Capitalised && before.sentence_start)) {
            return None;
        }
        let lx = &self.data.lexicon;
        if lower.as_slice() == ['c', 'a'] {
            return self.cedilla(id, before, ctx).map(|ca| (ca, 0.9));
        }
        let mut sibs: smallvec::SmallVec<[u32; 8]> = smallvec::SmallVec::new();
        self.data.accent.candidates(lx, lower.as_slice(), &mut sibs);
        let forms = sibs.iter().filter(|s| lx.fpm_fr(**s) > 0.0).count();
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
        if before.p_fr < p.accent_cross_min_p_fr {
            // (little French around: not a word French has too (`tu me tues`), one that can take its
            // accents in two ways (`il depose`: dépose, déposé), nor a name (frederic))
            let sure = typed_fr == 0.0 && forms == 1 && lx.flags(id) & FLAG_CASED == 0;
            if !sure || self.french_reading(id, best, before) < p.accent_cross_reading {
                return None;
            }
        }
        // (a frequent English word in a French sentence may just be English: "said" stays unless
        // the French bigram vouches for the sibling, "de thé")
        if lx.fpm_en(id) >= p.accent_cross_bigram_above_fpm && !before.prev1_id.is_some_and(|w1| self.data.lm_fr.attested(w1, best)) {
            return None;
        }
        Some((best, (1.0 - (-(odds - p.accent_cross_min_odds) / 3.0).exp()).clamp(0.05, 1.0)))
    }

    /// `ca` is no French word (the count the lexicon has for it is `CA`, the turnover of business
    /// news): always `ça`, but for circa before a date, California in an address and English text.
    /// Asked again when the next word is there; `ca. 1850` too (boundary `.`), but a date may open a
    /// new sentence after a pair the corpora know (`c'est ça. 2024 ...`).
    fn cedilla(&self, typed: u32, before: &lang::Before, ctx: &Context) -> Option<u32> {
        let p = &self.params;
        let lx = &self.data.lexicon;
        let ca = lx.lookup_str("ça")?;
        let seen = before.prev1_id.is_some_and(|w| w != lm::SENT_START && self.data.lm_fr.attested(w, ca));
        if accent::ca_before_date_or_zip(ctx.after) && !(ctx.boundary == '.' && seen) {
            return None;
        }
        // (`San Francisco, ca te dit ?`)
        if accent::ca_after_city(ctx.before) && !before.next1_id.is_some_and(|n| self.data.lm_fr.attested(ca, n)) {
            return None;
        }
        // (a word far more English than French: was, the, said)
        let english_next = before.next1_id.is_some_and(|n| !self.data.lm_fr.attested(ca, n) && lx.fpm_en(n) > 20.0 * lx.fpm_fr(n));
        if before.p_fr >= p.cedilla_min_p_fr || (!english_next && self.french_reading(typed, ca, before) >= p.accent_cross_reading) {
            return Some(ca);
        }
        (before.p_fr >= p.cedilla_english_p_fr && !english_next).then_some(ca)
    }

    /// With little text to tell the language (`comme ca`, `ca va`): ln odds of the French word
    /// between its neighbours against the typed word between the same ones in English. The French
    /// side needs a pair the corpora saw.
    fn french_reading(&self, typed: u32, sib: u32, before: &lang::Before) -> f32 {
        let (p, fr) = (&self.params, &self.data.lm_fr);
        let prev = if before.sentence_start { Some(lm::SENT_START) } else { before.prev1_id };
        let next = before.next1_id;
        let seen = |a: Option<u32>, b: Option<u32>| matches!((a, b), (Some(a), Some(b)) if a != lm::SENT_START && fr.attested(a, b));
        if !seen(prev, Some(sib)) && !seen(Some(sib), next) {
            return f32::NEG_INFINITY;
        }
        let p_fr = before.p_fr.clamp(0.01, 0.99);
        let mut odds = (p_fr / (1.0 - p_fr)).ln() + correct::lm_logp(&self.data, p, sib, prev, 1.0) - correct::lm_logp(&self.data, p, typed, prev, 0.0);
        if let Some(n) = next {
            odds += correct::lm_logp(&self.data, p, n, Some(sib), 1.0) - correct::lm_logp(&self.data, p, n, Some(typed), 0.0);
        }
        odds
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
            // (`ca va`, `comme ca`: no need for more French than its two neighbours)
            if g == Gate::Short
                && let Some(id) = self.data.lexicon.lookup(lower_bytes)
                && gates::context_gate(&before).is_none()
                && gates::lexicon_gate(lower.as_slice(), lower_str, ctx, &self.personal, ctx.window_words, p).is_none()
                && let Some((sib, confidence)) = self.accent_cross(id, &lower, shape, &before, ctx)
            {
                let form = self.data.lexicon.form(sib);
                let text = if shape == Casing::Capitalised || wants_capital { caps::capitalise(&form.chars().collect::<Vec<_>>()) } else { form.to_string() };
                return replace(text, Kind::Accent, confidence, Reason::AccentCross);
            }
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
                && let Some((sib, confidence)) = self.accent_cross(id, &lower, shape, &before, ctx)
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
        let scorer = Scorer::new(&self.data, p, self.kb(ctx.layout), &self.personal, self.now);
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

