//! The second look: after a word boundary, re-read a word typed a moment ago with the words that
//! came after it, and say whether it should change. Each alternative (`candidates.rs`) is a
//! variant of the sentence; the language model scores the changed word and the words after it,
//! given everything before it; the rule below decides.
//!
//! Rule (SPEC §2: a wrong change costs more than a missed one): the best alternative must beat
//! the text as typed by a clear margin, the margin of its kind, raised by the engine's protection
//! score; and it must beat the runner-up, or nothing happens. One word at a time, earlier fixes
//! first, never a word the candidate rules exclude.
//! Pure parts (tested): `decide`, `due`, `right_end`, `left_start`, and the whole reviewer over
//! a scripted `Lm`. Doc: docs/research/M3-sentence.md.

use engine::Engine;
use engine::keyboard::KeyboardModel;

use crate::candidates::{Candidate, CandidateParams, Env, Proposal, Skip, propose};
use crate::confusion::{Confusions, Kind};
use crate::family::Families;
use crate::llm::{Lm, Token};
use crate::words::{Word, split};

/// A change to a word before the caret.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    /// Index of the word in the text (whitespace-separated tokens, from 0).
    pub word_index: usize,
    /// The word's core as typed, and what it becomes.
    pub from: String,
    pub to: String,
    /// How far the winner is above what the rule asked, in natural-log units (≥ 0).
    pub margin: f32,
    pub kind: Kind,
    /// Byte span of `from` in the text given to `review`.
    pub start: usize,
    pub end: usize,
}

/// What the model reads before the user's text (docs/research/M3b-grammar.md §3).
pub const PREAMBLE_EN: &str = "Here is a text written in correct English, with perfect grammar and spelling.\n\n";
pub const PREAMBLE_FR: &str = "Voici un texte écrit dans un français correct, sans aucune faute de grammaire ni d'orthographe.\n\n";

/// The decision thresholds (natural-log units: 2.3 is 10:1, 4.6 is 100:1).
#[derive(Clone, Debug)]
pub struct Config {
    /// Words that must follow a word before it is looked at (its right context).
    pub lag: usize,
    /// Words after the word that are scored with it.
    pub max_right: usize,
    /// How much text before the word the model reads (cut at a sentence start).
    pub max_left_chars: usize,
    /// Margin over the typed text, per kind of alternative.
    pub margin_set: f32,
    pub margin_apostrophe: f32,
    pub margin_agreement: f32,
    pub margin_participle: f32,
    pub margin_spelling: f32,
    pub margin_rare: f32,
    /// The inflection families (`family.rs`): English -s, English verb forms, French gender
    /// and number, French verb persons.
    pub margin_number: f32,
    pub margin_verb_form: f32,
    pub margin_accord: f32,
    pub margin_gender: f32,
    pub margin_conjugation: f32,
    /// Taken off the score of an English verb-form alternative (`Kind::VerbForm`) before the
    /// alternatives are compared: changing the tense changes what is said, so the form that
    /// only fixes number or person (was for were) goes first, and "is" needs a real lead.
    pub tense_penalty: f32,
    /// A family form must also win at the word itself, read with the text before it only, by
    /// this much: what a form must agree with (determiner, subject, auxiliary) comes before it.
    /// When only the words after it speak ("the dogs barks": dog?), they are the ones to look at.
    pub own_min: f32,
    /// Added margin per unit of the engine's protection score (spelling only).
    pub k_protect: f32,
    /// The winner must beat the next alternative by this much (more for a spelling candidate:
    /// the typed non-word scores badly whatever it was meant to be, so the lead over it says
    /// little and the lead over the other candidates says the most).
    pub runner_up: f32,
    pub runner_up_spelling: f32,
    /// Weight of the keyboard cost of a spelling candidate.
    pub w_cost: f32,
    /// Text the model reads before the user's text, by the language of the word looked at
    /// (empty: nothing). It says what kind of text follows: carefully written, so a form that
    /// does not agree is a surprise.
    pub preamble_en: String,
    pub preamble_fr: String,
    pub candidates: CandidateParams,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            lag: 2,
            max_right: 3,
            max_left_chars: 600,
            margin_set: 5.0,
            margin_apostrophe: 3.0,
            margin_agreement: 3.5,
            margin_participle: 4.0,
            margin_spelling: 8.0,
            margin_rare: 6.0,
            margin_number: 5.0,
            margin_verb_form: 3.0,
            margin_accord: 5.0,
            margin_gender: 9.0,
            margin_conjugation: 5.0,
            tense_penalty: 3.0,
            own_min: 3.0,
            k_protect: 8.0,
            runner_up: 1.5,
            runner_up_spelling: 3.0,
            w_cost: 1.0,
            preamble_en: PREAMBLE_EN.to_string(),
            preamble_fr: PREAMBLE_FR.to_string(),
            candidates: CandidateParams::default(),
        }
    }
}

impl Config {
    pub fn margin(&self, kind: Kind) -> f32 {
        match kind {
            Kind::Set => self.margin_set,
            Kind::Apostrophe => self.margin_apostrophe,
            Kind::Agreement => self.margin_agreement,
            Kind::Participle => self.margin_participle,
            Kind::Spelling => self.margin_spelling,
            Kind::RareWord => self.margin_rare,
            Kind::Number => self.margin_number,
            Kind::VerbForm => self.margin_verb_form,
            Kind::Accord => self.margin_accord,
            Kind::Gender => self.margin_gender,
            Kind::Conjugation => self.margin_conjugation,
        }
    }

    /// Set a threshold by name (the bench's `--set name=value`).
    pub fn set(&mut self, name: &str, value: f32) -> bool {
        match name {
            "lag" => self.lag = value as usize,
            "max_right" => self.max_right = value as usize,
            "max_left_chars" => self.max_left_chars = value as usize,
            "margin_set" => self.margin_set = value,
            "margin_apostrophe" => self.margin_apostrophe = value,
            "margin_agreement" => self.margin_agreement = value,
            "margin_participle" => self.margin_participle = value,
            "margin_spelling" => self.margin_spelling = value,
            "margin_rare" => self.margin_rare = value,
            "margin_number" => self.margin_number = value,
            "margin_verb_form" => self.margin_verb_form = value,
            "margin_accord" => self.margin_accord = value,
            "margin_gender" => self.margin_gender = value,
            "tense_penalty" => self.tense_penalty = value,
            "preamble" if value == 0.0 => {
                self.preamble_en.clear();
                self.preamble_fr.clear();
            }
            "margin_conjugation" => self.margin_conjugation = value,
            "own_min" => self.own_min = value,
            "family_en" => self.candidates.family_en = value != 0.0,
            "family_fr" => self.candidates.family_fr = value != 0.0,
            "family" => {
                self.candidates.family_en = value != 0.0;
                self.candidates.family_fr = value != 0.0;
            }
            "family_max" => self.candidates.family_max = value as usize,
            "family_min_fpm" => self.candidates.family_min_fpm = value,
            "family_min_fpm_fr" => self.candidates.family_min_fpm_fr = value,
            "article" => self.candidates.article = value != 0.0,
            "french" => self.candidates.french = value != 0.0,
            "k_protect" => self.k_protect = value,
            "runner_up" => self.runner_up = value,
            "runner_up_spelling" => self.runner_up_spelling = value,
            "fallback_min_fpm" => self.candidates.fallback_min_fpm = value,
            "w_cost" => self.w_cost = value,
            "max_protect" => self.candidates.max_protect = value,
            "max_spelling" => self.candidates.max_spelling = value as usize,
            "rare_max_fpm" => self.candidates.rare_max_fpm = value,
            "rare_max_len" => self.candidates.rare_max_len = value as usize,
            "fr_min_p" => self.candidates.fr_min_p = value,
            _ => return false,
        }
        true
    }
}

/// The decision over scored alternatives: `typed` is the log-probability of the text as typed,
/// `scores[i]` that of candidate `i`. Returns the winner and its margin above the threshold.
pub fn decide(cfg: &Config, typed: f32, cands: &[Candidate], scores: &[f32], protect: f32) -> Option<(usize, f32)> {
    decide_split(cfg, typed, cands, scores, protect, None)
}

/// `decide`, with `own[i]`: how much candidate `i` beats the typed word at the word itself,
/// before the words after it are read (None: not measured). A family form (`Kind::is_family`)
/// that wins only through the words after it changes nothing.
pub fn decide_split(cfg: &Config, typed: f32, cands: &[Candidate], scores: &[f32], protect: f32, own: Option<&[f32]>) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    let mut second = f32::NEG_INFINITY;
    for (i, c) in cands.iter().enumerate() {
        let Some(&s) = scores.get(i) else { break };
        let adj = s - cfg.w_cost * c.cost - if c.kind == Kind::VerbForm { cfg.tense_penalty } else { 0.0 };
        match best {
            Some((_, b)) if adj <= b => second = second.max(adj),
            Some((_, b)) => {
                second = b;
                best = Some((i, adj));
            }
            None => best = Some((i, adj)),
        }
    }
    let (i, adj) = best?;
    let kind = cands[i].kind;
    let need = cfg.margin(kind) + if kind == Kind::Spelling { cfg.k_protect * protect } else { 0.0 };
    let over = adj - typed - need;
    let lead = if matches!(kind, Kind::Spelling | Kind::RareWord) { cfg.runner_up_spelling } else { cfg.runner_up };
    if !over.is_finite() || over < 0.0 || adj - second < lead {
        return None;
    }
    if kind.is_family()
        && let Some(own) = own.and_then(|o| o.get(i))
        && *own < cfg.own_min
    {
        return None;
    }
    Some((i, over))
}

/// The words due for a look once the text ends with word `n - 1`: the word that now has `lag`
/// words after it, and, when the sentence just ended (or `flush`), the words after it too. All
/// in the sentence of the last word.
pub fn due(words: &[Word], lag: usize, flush: bool) -> std::ops::Range<usize> {
    let n = words.len();
    if n == 0 {
        return 0..0;
    }
    let last = n - 1;
    // the first word of the last word's sentence
    let mut first = last;
    while first > 0 && !words[first - 1].ends_sentence {
        first -= 1;
    }
    let from = last.saturating_sub(lag).max(first);
    if flush || words[last].ends_sentence {
        from..n
    } else if last >= lag && last - lag >= first {
        (last - lag)..(last - lag + 1)
    } else {
        0..0
    }
}

/// One past the last word scored with word `i`: up to `max_right` words, not past its sentence.
pub fn right_end(words: &[Word], i: usize, max_right: usize) -> usize {
    let mut j = i;
    while j + 1 < words.len() && j - i < max_right && !words[j].ends_sentence {
        j += 1;
    }
    j + 1
}

/// Where the model starts reading before word `i`: the earliest sentence start within
/// `max_chars` (so the start moves once per sentence, and the cached prefix stays valid while
/// the user types); a sentence longer than that is cut at a word.
pub fn left_start(words: &[Word], i: usize, max_chars: usize) -> usize {
    let at = words[i].start;
    let mut best: Option<usize> = None;
    let mut j = i;
    loop {
        if at - words[j].start > max_chars {
            break;
        }
        if j == 0 || words[j - 1].ends_sentence {
            best = Some(j);
        }
        if j == 0 {
            break;
        }
        j -= 1;
    }
    best.unwrap_or_else(|| (0..=i).find(|&k| at - words[k].start <= max_chars).unwrap_or(i))
}

/// What a look at one word found (for the bench's log and the "why?" view).
#[derive(Clone, Debug)]
pub struct Look {
    pub word_index: usize,
    pub typed: String,
    pub candidates: Vec<Candidate>,
    /// Log-probability of the typed text and of each candidate (word + right context).
    pub typed_score: f32,
    pub scores: Vec<f32>,
    /// Per candidate: its lead over the typed word at the word itself (text before it only).
    pub own: Vec<f32>,
    pub protect: f32,
    pub chosen: Option<usize>,
    /// Tokens sent to the model for this look.
    pub tokens: usize,
}

/// The reviewer: a language model, the confusion table and the thresholds.
pub struct Reviewer<L: Lm> {
    lm: L,
    table: Confusions,
    families: Families,
    cfg: Config,
    kb: Option<(engine::Layout, KeyboardModel)>,
    /// Every look of the last `review` call (cleared at each call).
    pub looks: Vec<Look>,
    /// The words of the last call that got no look, and why.
    pub skips: Vec<(usize, Skip)>,
}

impl<L: Lm> Reviewer<L> {
    pub fn new(lm: L, cfg: Config) -> Reviewer<L> {
        Reviewer { lm, table: Confusions::shipped(), families: Families::shipped(), cfg, kb: None, looks: Vec::new(), skips: Vec::new() }
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.cfg
    }

    pub fn lm(&self) -> &L {
        &self.lm
    }

    pub fn lm_mut(&mut self) -> &mut L {
        &mut self.lm
    }

    pub fn table(&self) -> &Confusions {
        &self.table
    }

    /// Look at the words that are due now that `text` (everything before the caret, ending at
    /// a word boundary) has grown by one word. `flush`: the user paused, look at the last words
    /// too. Fixes come in text order; apply them to the text before the next call.
    pub fn review(&mut self, engine: &Engine, text: &str, env: &Env, flush: bool) -> Vec<Fix> {
        let range = due(&split(text), self.cfg.lag, flush);
        self.review_range(engine, text, env, range)
    }

    /// Look at every word of `text` (a "check this" command; also the tests).
    pub fn review_all(&mut self, engine: &Engine, text: &str, env: &Env) -> Vec<Fix> {
        let n = split(text).len();
        self.review_range(engine, text, env, 0..n)
    }

    /// Look at the words of `range` (indices into `words::split(text)`): the app keeps its own
    /// "looked at up to here" mark, so a request it skipped never leaves a word unread.
    pub fn review_range(&mut self, engine: &Engine, text: &str, env: &Env, range: std::ops::Range<usize>) -> Vec<Fix> {
        self.looks.clear();
        self.skips.clear();
        let original = split(text);
        let mut fixes = Vec::new();
        // the working copy carries the fixes made so far, so a later word is read in their light
        let mut work = text.to_string();
        for i in range {
            let words = split(&work);
            if words.len() != original.len() {
                break;
            }
            let Some((to, kind, margin)) = self.look(engine, &work, &words, i, env) else { continue };
            let w = words[i];
            let from = original[i].core(text).to_string();
            work.replace_range(w.core_start..w.core_end, &to);
            fixes.push(Fix { word_index: i, from, to, margin, kind, start: original[i].core_start, end: original[i].core_end });
        }
        fixes
    }

    fn look(&mut self, engine: &Engine, text: &str, words: &[Word], i: usize, env: &Env) -> Option<(String, Kind, f32)> {
        if self.kb.as_ref().is_none_or(|(l, _)| *l != env.layout) {
            self.kb = Some((env.layout, KeyboardModel::new(env.layout, engine.params())));
        }
        let kb = &self.kb.as_ref()?.1;
        let Proposal { candidates, protect, p_fr, .. } = match propose(engine, &self.table, &self.families, kb, &self.cfg.candidates, text, words, i, env) {
            Ok(p) => p,
            Err(skip) => {
                self.skips.push((i, skip));
                return None;
            }
        };
        let w = words[i];
        let first = left_start(words, i, self.cfg.max_left_chars);
        let end = words[right_end(words, i, self.cfg.max_right) - 1].end;
        // the prefix ends where the previous word ends; the variant starts with the space
        let cut = if i > first { words[i - 1].end } else { w.start };
        let mut prefix: Vec<Token> = vec![self.lm.start_token()];
        let preamble = if p_fr >= self.cfg.candidates.fr_min_p { &self.cfg.preamble_fr } else { &self.cfg.preamble_en };
        if !preamble.is_empty() {
            prefix.extend(self.lm.tokenize(preamble));
        }
        prefix.extend(self.lm.tokenize(&text[words[first].start..cut]));
        let variant = |core: &str| format!("{}{}{}", &text[cut..w.core_start], core, &text[w.core_end..end]);
        let mut variants: Vec<Vec<Token>> = Vec::with_capacity(candidates.len() + 1);
        variants.push(self.lm.tokenize(&variant(w.core(text))));
        for c in &candidates {
            variants.push(self.lm.tokenize(&variant(&c.to)));
        }
        let tokens = variants.iter().map(|v| v.len() + 1).sum();
        let rows = self.lm.score(&prefix, &variants).ok()?;
        let totals: Vec<f32> = rows.iter().map(|r| r.iter().sum()).collect();
        let (typed_score, scores) = totals.split_first()?;
        // the part of each score that belongs to the word itself: its first `n` tokens, when
        // the variant's tokens start with the tokens of the word alone (else: the whole score)
        let own_score = |k: usize, core: &str| -> f32 {
            let alone = self.lm.tokenize(&format!("{}{}", &text[cut..w.core_start], core));
            if alone.len() <= variants[k].len() && variants[k][..alone.len()] == alone[..] { rows[k][..alone.len()].iter().sum() } else { totals[k] }
        };
        let typed_own = own_score(0, w.core(text));
        let own: Vec<f32> = candidates.iter().enumerate().map(|(k, c)| own_score(k + 1, &c.to) - typed_own).collect();
        let chosen = decide_split(&self.cfg, *typed_score, &candidates, scores, protect, Some(&own));
        let result = chosen.map(|(k, over)| (candidates[k].to.clone(), candidates[k].kind, over));
        self.looks.push(Look { word_index: i, typed: w.core(text).to_string(), candidates, typed_score: *typed_score, scores: scores.to_vec(), own, protect, chosen: chosen.map(|c| c.0), tokens });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(to: &str, kind: Kind, cost: f32) -> Candidate {
        Candidate { to: to.to_string(), kind, cost }
    }

    #[test]
    fn a_clear_winner_changes_the_word() {
        let cfg = Config::default();
        let c = [cand("there", Kind::Set, 0.0), cand("they're", Kind::Set, 0.0)];
        let got = decide(&cfg, -20.0, &c, &[-10.0, -18.0], 0.0);
        assert_eq!(got.map(|g| g.0), Some(0));
        assert!((got.unwrap().1 - (10.0 - cfg.margin_set)).abs() < 1e-5);
    }

    #[test]
    fn a_small_lead_leaves_the_text_alone() {
        let cfg = Config::default();
        let c = [cand("there", Kind::Set, 0.0)];
        assert_eq!(decide(&cfg, -13.0, &c, &[-10.0], 0.0), None);
        // the typed text is the likelier one
        assert_eq!(decide(&cfg, -8.0, &c, &[-10.0], 0.0), None);
    }

    #[test]
    fn two_close_alternatives_mean_doubt() {
        let cfg = Config::default();
        let c = [cand("that", Kind::RareWord, 1.2), cand("than", Kind::RareWord, 1.2), cand("the", Kind::RareWord, 1.2)];
        assert_eq!(decide(&cfg, -30.0, &c, &[-10.0, -10.5, -19.0], 0.0), None);
        assert_eq!(decide(&cfg, -30.0, &c, &[-10.0, -14.0, -19.0], 0.0).map(|g| g.0), Some(0));
        // a spelling candidate needs a longer lead than a table alternative
        assert_eq!(decide(&cfg, -30.0, &c, &[-10.0, -12.0, -19.0], 0.0), None);
        let sets = [cand("there", Kind::Set, 0.0), cand("they're", Kind::Set, 0.0)];
        assert_eq!(decide(&cfg, -30.0, &sets, &[-10.0, -12.0], 0.0).map(|g| g.0), Some(0));
    }

    #[test]
    fn the_keyboard_cost_and_the_protection_count() {
        let cfg = Config::default();
        // the costlier edit loses although the model likes it a little more
        let c = [cand("form", Kind::Spelling, 1.0), cand("farm", Kind::Spelling, 5.5)];
        assert_eq!(decide(&cfg, -40.0, &c, &[-12.0, -11.0], 0.0).map(|g| g.0), Some(0));
        // a protected word needs more
        let c = [cand("throne", Kind::Spelling, 1.0)];
        assert!(decide(&cfg, -22.0, &c, &[-10.0], 0.0).is_some());
        assert!(decide(&cfg, -22.0, &c, &[-10.0], 0.4).is_none());
    }

    #[test]
    fn a_family_form_must_win_at_the_word_itself() {
        let cfg = Config::default();
        let c = [cand("dog", Kind::Number, 0.0)];
        // "the dogs barks": dog wins by 8 with the words after it, by nothing before them
        assert_eq!(decide_split(&cfg, -26.0, &c, &[-18.0], 0.0, Some(&[0.2])), None);
        assert_eq!(decide_split(&cfg, -26.0, &c, &[-18.0], 0.0, Some(&[cfg.own_min + 0.1])).map(|g| g.0), Some(0));
        // not measured: the whole score decides
        assert_eq!(decide_split(&cfg, -26.0, &c, &[-18.0], 0.0, None).map(|g| g.0), Some(0));
        // the other kinds are read with both sides, as before
        let c = [cand("there", Kind::Set, 0.0)];
        assert_eq!(decide_split(&cfg, -26.0, &c, &[-18.0], 0.0, Some(&[-1.0])).map(|g| g.0), Some(0));
    }

    #[test]
    fn the_form_that_keeps_the_tense_goes_first() {
        let cfg = Config::default();
        // "the dogs was": the model likes "is" a little more than "were"; "were" keeps the tense
        let c = [cand("were", Kind::Number, 0.0), cand("is", Kind::VerbForm, 0.0)];
        assert_eq!(decide(&cfg, -20.0, &c, &[-11.0, -10.0], 0.0).map(|g| g.0), Some(0));
        // a tense change wins when it leads by more than the penalty and the runner-up margin
        assert_eq!(decide(&cfg, -20.0, &c, &[-11.0, -6.0], 0.0).map(|g| g.0), Some(1));
        assert_eq!(decide(&cfg, -20.0, &c, &[-11.0, -8.0], 0.0), None);
    }

    #[test]
    fn nothing_to_weigh_is_no_decision() {
        let cfg = Config::default();
        assert_eq!(decide(&cfg, -5.0, &[], &[], 0.0), None);
        let c = [cand("x", Kind::Set, 0.0)];
        assert_eq!(decide(&cfg, f32::NEG_INFINITY, &c, &[f32::NEG_INFINITY], 0.0), None);
    }

    #[test]
    fn the_due_word_has_lag_words_after_it() {
        let t = "one two three four";
        let w = split(t);
        assert_eq!(due(&w, 2, false), 1..2);
        assert_eq!(due(&w[..2], 2, false), 0..0);
        assert_eq!(due(&w[..3], 2, false), 0..1);
        assert_eq!(due(&w, 2, true), 1..4);
        assert_eq!(due(&[], 2, true), 0..0);
    }

    #[test]
    fn a_sentence_end_brings_the_last_words() {
        let t = "First one here. It start to work.";
        let w = split(t);
        // "It" was looked at when "to" came; "work." ends the sentence, so the rest is due
        assert_eq!(due(&w, 2, false), 4..7);
        // one word into a new sentence: nothing of the old one, nothing new yet
        let t2 = "First one here. It";
        assert_eq!(due(&split(t2), 2, false), 0..0);
        let t3 = "First one here. It start to";
        assert_eq!(due(&split(t3), 2, false), 3..4);
        // a short sentence is looked at whole when it ends
        assert_eq!(due(&split("Hi there. Ok."), 2, false), 2..3);
    }

    #[test]
    fn right_context_stops_at_the_sentence() {
        let t = "It start to work. Then more words";
        let w = split(t);
        assert_eq!(right_end(&w, 1, 3), 4);
        assert_eq!(right_end(&w, 1, 1), 3);
        assert_eq!(right_end(&w, 3, 3), 4);
        assert_eq!(right_end(&w, 4, 3), 7);
        assert_eq!(right_end(&w, 6, 3), 7);
    }

    #[test]
    fn the_left_context_starts_at_a_sentence() {
        let t = "Aaa bbb. Ccc ddd eee. Fff ggg hhh";
        let w = split(t);
        // everything fits: start of the text
        assert_eq!(left_start(&w, 7, 600), 0);
        // only the last sentence and a bit fit: start of the nearest sentence that fits
        assert_eq!(left_start(&w, 7, 21), 2);
        assert_eq!(left_start(&w, 7, 8), 5);
        // one long sentence: cut at a word
        let long = "a1 a2 a3 a4 a5 a6 a7 a8";
        let lw = split(long);
        assert_eq!(left_start(&lw, 7, 7), 5);
    }
}
