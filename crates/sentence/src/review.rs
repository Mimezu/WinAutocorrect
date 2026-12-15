//! The second look: after a word boundary, re-read a word typed a moment ago with the words that
//! came after it, and say whether it should change. Each alternative (`candidates.rs`) is a
//! variant of the sentence; the language model scores the changed word and the words after it,
//! given everything before it; the rule below decides.
//!
//! Rule (SPEC §2: a wrong change costs more than a missed one): the best alternative must beat
//! the text as typed by a clear margin, the margin of its kind, raised by the engine's protection
//! score; and it must beat the runner-up, or nothing happens. One word at a time, earlier fixes
//! first, never a word the candidate rules exclude. Two checks can still refuse a change the
//! rule decided: at an open end of the text it must also hold with a full stop after the word
//! (`Config::open_end_min`), and a spelling or dictionary-word change must hold when the
//! sentence is read once more as casual text (`Config::second_slack`).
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

/// Bare verbs (and the adverbs that sit between will and its verb) that make a typed "ill"
/// the contraction: "ill call you", "ill probably go". None of them follows the adjective.
pub fn ill_takes_verb(next: &str) -> bool {
    matches!(
        next,
        "be" | "go" | "do" | "call" | "send" | "see" | "have" | "get" | "try" | "make" | "take" | "let" | "tell" | "text" | "check" | "come" | "bring" | "give" | "look" | "keep" | "start" | "stop" | "write" | "talk" | "ask" | "wait" | "buy" | "pay" | "put" | "show" | "help" | "find" | "play" | "work" | "leave" | "meet" | "pick" | "grab" | "need" | "message" | "email" | "fix" | "read" | "join" | "head" | "think" | "probably" | "just" | "never" | "always" | "still" | "also" | "definitely" | "update" | "post" | "share" | "finish" | "handle" | "explain" | "ping" | "follow" | "drop" | "sleep" | "eat" | "use" | "add" | "remove" | "run" | "test" | "push" | "figure" | "deal" | "cook" | "drive"
    )
}

/// What the model reads before the user's text (docs/research/M3b-grammar.md §3).
pub const PREAMBLE_EN: &str = "Here is a text written in correct English, with perfect grammar and spelling.\n\n";
pub const PREAMBLE_FR: &str = "Voici un texte écrit dans un français correct, sans aucune faute de grammaire ni d'orthographe.\n\n";

/// What the model reads before the word's sentence at the second reading (`Config::second_slack`).
pub const SECOND_EN: &str = "Chat messages between friends:\n\n";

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
    /// A real-word alternative of the engine's (`Kind::RealWord`).
    pub margin_real_word: f32,
    /// English number changes only with a cue in the words before (`numcue.rs`).
    pub number_cue: bool,
    /// English verb-form changes only with an auxiliary or a past word that wants the form.
    pub verb_cue: bool,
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
    /// At an open end of the text (no word, punctuation or line break after the word) the
    /// model cannot tell a finished sentence from one that goes on. A change between two
    /// dictionary words (set, real-word, rare-word) is then read a second time with a full stop
    /// after the word, and must lead there by this much too (off when infinite and negative).
    pub open_end_min: f32,
    /// The second reading (English; spelling, set, rare-word and real-word changes): a change
    /// the rule decided is read once more, the word's sentence alone after another opening line
    /// (`second_en`: casual text, where names, short forms and loose wording are at home). The
    /// change is made when the winner still leads the typed word there by what its kind asks
    /// less this much (off when infinite). A real mistake is one under any heading; a name or
    /// an abbreviation that only loses to a dictionary word in "correct English" (`adw
    /// launcher` -> add) is not. The forms of one word (number, verb form, agreement) have
    /// their own test in the words before them and are not read twice.
    pub second_slack: f32,
    pub second_en: String,
    /// The word-pair screen (English): before asking the model, each candidate is scored with
    /// the engine's own word pairs (the word before and the word after); when none comes
    /// within this much of the typed word, the look is skipped (off when -infinity). A
    /// candidate the dictionary cannot place keeps the look.
    pub pair_screen: f32,
    /// Looks the word-pair screen never skips: 0 none, 1 those with an agreement candidate,
    /// 2 those with any grammar candidate (agreement, participle, another form of the word).
    pub pair_screen_keep: f32,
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
            margin_rare: 8.2,
            margin_real_word: 7.5,
            number_cue: true,
            verb_cue: true,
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
            open_end_min: 3.0,
            second_slack: 4.0,
            second_en: SECOND_EN.to_string(),
            // (-4 with every grammar look kept: the same fixes and the same false changes on the
            // web, private web, test and dev sets, with 45-50 % fewer looks on web text;
            // -2 lost two right fixes, and -4 without keeping grammar looks lost one)
            pair_screen: -4.0,
            pair_screen_keep: 2.0,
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
            Kind::RealWord => self.margin_real_word,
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
            "margin_real_word" => self.margin_real_word = value,
            "number_cue" => self.number_cue = value != 0.0,
            "verb_cue" => self.verb_cue = value != 0.0,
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
            "second_slack" => self.second_slack = value,
            "pair_screen" => self.pair_screen = value,
            "pair_screen_keep" => self.pair_screen_keep = value,
            "open_end_min" => self.open_end_min = value,
            "max_protect" => self.candidates.max_protect = value,
            "max_spelling" => self.candidates.max_spelling = value as usize,
            "rare_max_fpm" => self.candidates.rare_max_fpm = value,
            "rare_max_len" => self.candidates.rare_max_len = value as usize,
            "fr_min_p" => self.candidates.fr_min_p = value,
            "real_word_min_llr" => self.candidates.real_word_min_llr = value,
            _ => return false,
        }
        true
    }
}

/// The decision over scored alternatives: `typed` is the log-probability of the text as typed,
/// `scores[i]` that of candidate `i`. Returns the winner and its margin above the threshold.
pub fn decide(cfg: &Config, typed: f32, cands: &[Candidate], scores: &[f32], protect: f32) -> Option<(usize, f32)> {
    decide_split(cfg, typed, cands, scores, protect, None, "")
}

/// `decide`, with `own[i]`: how much candidate `i` beats the typed word at the word itself,
/// before the words after it are read (None: not measured). A family form (`Kind::is_family`)
/// that wins only through the words after it changes nothing.
pub fn decide_split(cfg: &Config, typed: f32, cands: &[Candidate], scores: &[f32], protect: f32, own: Option<&[f32]>, typed_word: &str) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    let mut second: Option<(usize, f32)> = None;
    for (i, c) in cands.iter().enumerate() {
        let Some(&s) = scores.get(i) else { break };
        let adj = s - cfg.w_cost * c.cost - if c.kind == Kind::VerbForm { cfg.tense_penalty } else { 0.0 };
        match best {
            Some((_, b)) if adj <= b => {
                if second.is_none_or(|(_, s2)| adj > s2) {
                    second = Some((i, adj));
                }
            }
            Some(prev) => {
                second = Some(prev);
                best = Some((i, adj));
            }
            None => best = Some((i, adj)),
        }
    }
    let (mut i, mut adj) = best?;
    // (two spellings that are forms of one word, `servics` -> service / services: the one that
    // ends as typed)
    if let Some((j, s2)) = second
        && cands[i].kind == Kind::Spelling
        && cands[j].kind == Kind::Spelling
        && same_word(&cands[i].to, &cands[j].to)
    {
        let last = typed_word.chars().last().and_then(|c| c.to_lowercase().next());
        let fits = |w: &str| w.chars().last() == last;
        if fits(&cands[j].to) && !fits(&cands[i].to) {
            second = Some((i, adj));
            (i, adj) = (j, s2);
        }
    }
    let kind = cands[i].kind;
    let need = cfg.margin(kind) + if kind == Kind::Spelling { cfg.k_protect * protect } else { 0.0 };
    let over = adj - typed - need;
    let lead = if matches!(kind, Kind::Spelling | Kind::RareWord | Kind::RealWord) { cfg.runner_up_spelling } else { cfg.runner_up };
    // (two spellings that are forms of one word, `servics` -> service / services, need no lead:
    // the meaning is the same either way, and the misspelling is surely wrong)
    let close = second.is_some_and(|(j, s2)| adj - s2 < lead && !(kind == Kind::Spelling && cands[j].kind == Kind::Spelling && same_word(&cands[i].to, &cands[j].to)));
    if !over.is_finite() || over < 0.0 || close {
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

pub use engine::correct::same_word;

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

/// Where the model starts reading before word `i`: the whole text while it fits in
/// `max_chars`; past that, from an anchor that moves in steps of half of it, so the cached
/// prefix stays valid for about 50 words at a time instead of moving with the sentences (a
/// prefix that moves is read again whole: 200 ms on the CPU). `origin`: where `words` sit in
/// the field (the typed text's absolute offset), so a buffer that drops its start does not move
/// the anchor. From the anchor: a sentence start within a quarter of `max_chars`, else the
/// first word (so at least a quarter of `max_chars` is read).
pub fn left_start(words: &[Word], i: usize, max_chars: usize, origin: usize) -> usize {
    let at = words[i].start;
    if origin + at <= max_chars {
        return 0;
    }
    let step = (max_chars / 2).max(1);
    let anchor = ((origin + at - step) / step * step).saturating_sub(origin);
    let first = (0..=i).find(|&k| words[k].start >= anchor).unwrap_or(i);
    (first..=i).take_while(|&k| words[k].start <= anchor + step / 2).find(|&k| k == 0 || words[k - 1].ends_sentence).unwrap_or(first)
}

/// The first word of word `i`'s sentence, not before `first`.
pub fn sentence_start(words: &[Word], i: usize, first: usize) -> usize {
    let mut k = i;
    while k > first && !words[k - 1].ends_sentence {
        k -= 1;
    }
    k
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
    /// Log-probability of the typed word itself (0 when not measured), and how many tokens the
    /// typed word and each candidate take (empty when not measured).
    pub typed_own: f32,
    pub typed_ntok: usize,
    pub ntok: Vec<usize>,
    /// At an open end: the winner's lead when a full stop follows the word (`open_end_min`).
    pub closed: Option<f32>,
    /// The winner's lead at the second reading (`second_slack`), when there was one.
    pub second: Option<f32>,
    /// The candidate the first reading chose, before the two checks above.
    pub first_choice: Option<usize>,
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
    /// Looks the word-pair screen skipped (`Config::pair_screen`).
    pub screened: usize,
    /// Last error returned by `Lm::score`, if any.
    pub last_error: Option<String>,
    kb_hash: u64,
    pre_en: (String, Vec<Token>),
    pre_fr: (String, Vec<Token>),
    last_preamble_fr: Option<bool>,
}

impl<L: Lm> Reviewer<L> {
    pub fn new(lm: L, cfg: Config) -> Reviewer<L> {
        let pre_en = (cfg.preamble_en.clone(), lm.tokenize(&cfg.preamble_en));
        let pre_fr = (cfg.preamble_fr.clone(), lm.tokenize(&cfg.preamble_fr));
        Reviewer {
            lm,
            table: Confusions::shipped(),
            families: Families::shipped(),
            cfg,
            kb: None,
            looks: Vec::new(),
            skips: Vec::new(),
            screened: 0,
            last_error: None,
            kb_hash: 0,
            pre_en,
            pre_fr,
            last_preamble_fr: None,
        }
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
        self.last_error = None;
        let original = split(text);
        let mut fixes = Vec::new();
        // the working copy carries the fixes made so far, so a later word is read in their light
        let mut work = text.to_string();
        let mut removed_words = 0usize;
        for i in range {
            let words = split(&work);
            if words.len() + removed_words != original.len() {
                break;
            }
            let wi = i - removed_words;
            let Some((start, end, to, kind, margin)) = self.look(engine, &work, &words, wi, env) else { continue };
            let from = original[i].core(text).to_string();
            let (orig_start, orig_end) = if to.is_empty() && i > 0 {
                (original[i - 1].end, original[i].core_end)
            } else {
                (original[i].core_start, original[i].core_end)
            };
            work.replace_range(start..end, &to);
            if to.is_empty() {
                removed_words += 1;
            }
            fixes.push(Fix { word_index: i, from, to, margin, kind, start: orig_start, end: orig_end });
        }
        fixes
    }

    /// The keyboard model for `layout` and the engine's current costs.
    fn update_kb(&mut self, engine: &Engine, layout: engine::Layout) {
        let ep = engine.params();
        let p_hash = ep.cost_sub_adjacent.to_bits() as u64
            ^ ((ep.cost_sub_diagonal.to_bits() as u64) << 16)
            ^ ((ep.cost_delete.to_bits() as u64) << 32)
            ^ ((ep.cost_first_letter.to_bits() as u64) << 48);
        if self.kb.as_ref().is_none_or(|(l, _)| *l != layout) || self.kb_hash != p_hash {
            self.kb = Some((layout, KeyboardModel::new(layout, ep)));
            self.kb_hash = p_hash;
        }
    }

    /// The words the second look would weigh for word `i` of `text`, without asking the model
    /// (the bench's "was the right word among them" count). Empty where it would not look.
    pub fn candidates_for(&mut self, engine: &Engine, text: &str, i: usize, env: &Env) -> Vec<String> {
        let words = split(text);
        if i >= words.len() {
            return Vec::new();
        }
        self.update_kb(engine, env.layout);
        let Some((_, kb)) = self.kb.as_ref() else { return Vec::new() };
        match propose(engine, &self.table, &self.families, kb, &self.cfg.candidates, text, &words, i, env) {
            Ok(p) => p.candidates.into_iter().map(|c| c.to).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn look(&mut self, engine: &Engine, text: &str, words: &[Word], i: usize, env: &Env) -> Option<(usize, usize, String, Kind, f32)> {
        let w = words[i];
        // Duplicate-word deletion ("the the dog" -> "the dog") for accidental function-word repeats.
        if i > 0
            && !words[i - 1].ends_sentence
            && !words[i - 1].has_trailing_punct()
            && w.core(text).chars().all(|c| c.is_lowercase())
            && w.core(text).eq_ignore_ascii_case(words[i - 1].core(text))
            && is_repeat_candidate(w.core(text))
            // (a word after the repeat to judge by: with none, the shorter text always wins)
            && !w.ends_sentence
            && right_end(words, i, self.cfg.max_right) > i + 1
        {
            let first = left_start(words, i, self.cfg.max_left_chars, env.origin);
            let end = words[right_end(words, i, self.cfg.max_right) - 1].end;
            let cut = words[i - 1].end;
            // (the language the last look read in)
            let pre_toks = if self.last_preamble_fr == Some(true) { &self.pre_fr.1 } else { &self.pre_en.1 };
            let mut prefix: Vec<Token> = Vec::with_capacity(1 + pre_toks.len() + 64);
            prefix.push(self.lm.start_token());
            prefix.extend_from_slice(pre_toks);
            prefix.extend(self.lm.tokenize(&text[words[first].start..cut]));
            let keep_toks = self.lm.tokenize(&text[cut..end]);
            let del_toks = self.lm.tokenize(&text[w.core_end..end]);
            if let Ok(rows) = self.lm.score(&prefix, &[keep_toks, del_toks]) {
                let keep_s: f32 = rows[0].iter().sum();
                let del_s: f32 = rows[1].iter().sum();
                let over = del_s - keep_s - self.cfg.margin_set;
                if over >= 0.0 {
                    return Some((words[i - 1].end, w.core_end, String::new(), Kind::Set, over));
                }
            }
        }
        self.update_kb(engine, env.layout);
        let kb = &self.kb.as_ref()?.1;
        let Proposal { mut candidates, protect, p_fr, .. } = match propose(engine, &self.table, &self.families, kb, &self.cfg.candidates, text, words, i, env) {
            Ok(p) => p,
            Err(skip) => {
                self.skips.push((i, skip));
                return None;
            }
        };
        let w = words[i];
        // a change of number only where the words before say so (`numcue.rs`): `a mistakes`,
        // `three day`, `they was`; never `the results` -> result because it reads better
        if self.cfg.number_cue && p_fr < 0.5 {
            let mut before: Vec<String> = Vec::new();
            for j in (0..i).rev() {
                if words[j].has_trailing_punct() || before.len() == 3 {
                    break;
                }
                before.push(words[j].core(text).to_lowercase());
            }
            before.reverse();
            let before: Vec<&str> = before.iter().map(|s| s.as_str()).collect();
            let typed = w.core(text);
            // (the other words of the sentence, for the past-tense markers)
            let mut first = i;
            while first > 0 && !words[first - 1].core(text).is_empty() && !text[words[first - 1].core_end..words[first - 1].end].contains(['.', '!', '?']) {
                first -= 1;
            }
            let mut last = i;
            while last + 1 < words.len() && !text[words[last].core_end..words[last].end].contains(['.', '!', '?']) {
                last += 1;
            }
            let sentence: Vec<String> = (first..=last).filter(|&j| j != i).map(|j| words[j].core(text).to_lowercase()).collect();
            let sentence: Vec<&str> = sentence.iter().map(|s| s.as_str()).collect();
            let families = &self.families;
            // (a capital on the word before, where no sentence starts: a name, `Fred were`)
            let name_before = i > 0
                && !words[i - 1].has_trailing_punct()
                && words[i - 1].core(text).chars().next().is_some_and(|c| c.is_uppercase())
                && words[i - 1].core(text).chars().skip(1).all(|c| c.is_lowercase())
                // (`Canadians` is a plural)
                && !words[i - 1].core(text).ends_with('s')
                && i >= 2
                && !text[words[i - 2].core_end..words[i - 2].end].contains(['.', '!', '?']);
            let form_of = |to: &str| -> crate::numcue::Form {
                use crate::numcue::Form;
                let t = to.to_lowercase();
                if matches!(t.as_str(), "is" | "are" | "am") {
                    return Form::Present;
                }
                if matches!(t.as_str(), "was" | "were") {
                    return Form::Past;
                }
                if t.ends_with("ing") {
                    return Form::Ing;
                }
                if let Some(v) = families.irregular(&t).next() {
                    return match (v[0] == t, v[1] == t, v[2] == t) {
                        (true, _, _) => Form::Base,
                        (_, true, true) => Form::PastOrParticiple,
                        (_, true, false) => Form::Past,
                        (_, false, true) => Form::Participle,
                        _ => Form::Other,
                    };
                }
                if t.ends_with("ed") {
                    return Form::PastOrParticiple;
                }
                if typed.to_lowercase().starts_with(t.trim_end_matches('e')) && typed.len() > t.len() {
                    return Form::Base;
                }
                Form::Other
            };
            candidates.retain(|c| match c.kind {
                Kind::Number => crate::numcue::cue(&before, typed, &c.to, name_before) == crate::numcue::Cue::For,
                Kind::VerbForm if self.cfg.verb_cue => crate::numcue::verb_cue(&before, &sentence, form_of(&c.to)) == crate::numcue::Cue::For,
                _ => true,
            });
            if candidates.is_empty() {
                return None;
            }
        }
        // ill + a bare verb is I'll whatever the scores say (ill call, ill be, ill send): the
        // adjective is followed by a noun, a preposition or an adverb (ill health, ill for weeks)
        if w.core(text).eq_ignore_ascii_case("ill")
            && !w.has_trailing_punct()
            && let Some(next) = words.get(i + 1)
            && ill_takes_verb(&next.core(text).to_lowercase())
            && let Some(c) = candidates.iter().find(|c| c.kind == Kind::Apostrophe)
        {
            return Some((w.core_start, w.core_end, c.to.clone(), Kind::Apostrophe, 0.0));
        }
        let grammar = |k: Kind| match self.cfg.pair_screen_keep as i32 {
            0 => false,
            1 => k == Kind::Agreement,
            _ => k == Kind::Agreement || k == Kind::Participle || k.is_family(),
        };
        if self.cfg.pair_screen > f32::NEG_INFINITY && p_fr < 0.5 && !candidates.iter().any(|c| grammar(c.kind)) && pair_screened(engine, text, words, i, &candidates, self.cfg.pair_screen) {
            self.screened += 1;
            return None;
        }
        let first = left_start(words, i, self.cfg.max_left_chars, env.origin);
        let end = words[right_end(words, i, self.cfg.max_right) - 1].end;
        // the prefix ends where the previous word ends; the variant starts with the space
        let cut = if i > first { words[i - 1].end } else { w.start };
        let use_fr = match self.last_preamble_fr {
            Some(true) if p_fr <= (1.0 - self.cfg.candidates.fr_min_p).min(0.35) => false,
            Some(false) if p_fr >= self.cfg.candidates.fr_min_p.max(0.65) => true,
            Some(prev) => prev,
            None => p_fr >= self.cfg.candidates.fr_min_p,
        };
        self.last_preamble_fr = Some(use_fr);
        let pre_toks = if use_fr {
            if self.pre_fr.0 != self.cfg.preamble_fr {
                self.pre_fr = (self.cfg.preamble_fr.clone(), self.lm.tokenize(&self.cfg.preamble_fr));
            }
            &self.pre_fr.1
        } else {
            if self.pre_en.0 != self.cfg.preamble_en {
                self.pre_en = (self.cfg.preamble_en.clone(), self.lm.tokenize(&self.cfg.preamble_en));
            }
            &self.pre_en.1
        };
        let mut prefix: Vec<Token> = Vec::with_capacity(1 + pre_toks.len() + 64);
        prefix.push(self.lm.start_token());
        prefix.extend_from_slice(pre_toks);
        prefix.extend(self.lm.tokenize(&text[words[first].start..cut]));

        // Stage-1 zero-right-context short-circuit for pure family looks: read `own` without
        // decoding any right-context variants so >90% of clean nouns/verbs exit immediately.
        if self.lm.has_fast_next() && !candidates.is_empty() && candidates.iter().all(|c| c.kind.is_family()) && end > w.core_end && text[w.core_end..].starts_with(' ') {
            let gap = &text[cut..w.core_start];
            let typed_alone = self.lm.tokenize(&format!("{gap}{}", w.core(text)));
            let cand_toks_full: Vec<Vec<Token>> = candidates.iter().map(|c| self.lm.tokenize(&format!("{gap}{}", c.to))).collect();
            let all_single = typed_alone.len() == 1 && cand_toks_full.iter().all(|t| t.len() == 1);
            let (typed_s1, own, s1_tokens) = if all_single {
                let mut toks = Vec::with_capacity(candidates.len() + 1);
                toks.push(typed_alone[0]);
                toks.extend(cand_toks_full.iter().map(|t| t[0]));
                let s1 = match self.lm.score_next(&prefix, &toks) {
                    Ok(s) => s,
                    Err(e) => {
                        self.last_error = Some(e);
                        return None;
                    }
                };
                let t_s1 = s1[0];
                let own: Vec<f32> = s1[1..].iter().map(|&s| s - t_s1).collect();
                (t_s1, own, 1usize)
            } else {
                let mut alone_variants = Vec::with_capacity(candidates.len() + 1);
                alone_variants.push(typed_alone);
                alone_variants.extend(cand_toks_full);
                let alone_tokens = alone_variants.iter().map(|v| v.len() + 1).sum();
                let alone_rows = match self.lm.score(&prefix, &alone_variants) {
                    Ok(r) => r,
                    Err(e) => {
                        self.last_error = Some(e);
                        return None;
                    }
                };
                let t_s1: f32 = alone_rows[0].iter().sum();
                let own: Vec<f32> = alone_rows[1..].iter().map(|r| r.iter().sum::<f32>() - t_s1).collect();
                (t_s1, own, alone_tokens)
            };
            if !own.iter().any(|&o| o >= self.cfg.own_min) {
                self.looks.push(Look {
                    word_index: i,
                    typed: w.core(text).to_string(),
                    candidates,
                    typed_score: typed_s1,
                    scores: Vec::new(),
                    own,
                    protect,
                    chosen: None,
                    tokens: s1_tokens,
                    typed_own: typed_s1,
                    typed_ntok: 0,
                    ntok: Vec::new(),
                    closed: None,
                    second: None,
                    first_choice: None,
                });
                return None;
            }
            // Keep any candidate that passes or is within 2.0 nats of `own_min` (so
            // runner-up margin checks in Stage 2 remain conservative).
            let floor = self.cfg.own_min - 2.0;
            let mut kept = Vec::with_capacity(candidates.len());
            for (idx, c) in candidates.into_iter().enumerate() {
                if own[idx] >= floor {
                    kept.push(c);
                }
            }
            candidates = kept;
        }
        let variant = |core: &str| format!("{}{}{}", &text[cut..w.core_start], core, &text[w.core_end..end]);
        let mut variants: Vec<Vec<Token>> = Vec::with_capacity(candidates.len() + 1);
        variants.push(self.lm.tokenize(&variant(w.core(text))));
        for c in &candidates {
            variants.push(self.lm.tokenize(&variant(&c.to)));
        }
        let tokens = variants.iter().map(|v| v.len() + 1).sum();
        let rows = match self.lm.score(&prefix, &variants) {
            Ok(r) => r,
            Err(e) => {
                self.last_error = Some(e);
                return None;
            }
        };
        let totals: Vec<f32> = rows.iter().map(|r| r.iter().sum()).collect();
        let (typed_score, scores) = totals.split_first()?;
        // the part of each score that belongs to the word itself: its first `n` tokens, when
        // the variant's tokens start with the tokens of the word alone (else: the whole score)
        let own_score = |k: usize, core: &str| -> (f32, usize) {
            let alone = self.lm.tokenize(&format!("{}{}", &text[cut..w.core_start], core));
            if alone.len() <= variants[k].len() && variants[k][..alone.len()] == alone[..] { (rows[k][..alone.len()].iter().sum(), alone.len()) } else { (totals[k], variants[k].len()) }
        };
        let (typed_own, typed_ntok) = own_score(0, w.core(text));
        let (own, ntok): (Vec<f32>, Vec<usize>) = candidates.iter().enumerate().map(|(k, c)| own_score(k + 1, &c.to)).map(|(s, n)| (s - typed_own, n)).unzip();
        let chosen = decide_split(&self.cfg, *typed_score, &candidates, scores, protect, Some(&own), w.core(text));
        // At an open end the winner of a pair of dictionary words is read again as the end of a
        // sentence: `upgrading too` loses to `upgrading to` (… something), `upgrading too.` does
        // not. Only a change that holds both ways is made now; the other waits for the words
        // after it (the app reads the word again once they are typed).
        let mut closed = None;
        let first_choice = chosen.map(|c| c.0);
        let mut chosen = chosen;
        if let Some((k, _)) = chosen
            && matches!(candidates[k].kind, Kind::Set | Kind::RealWord | Kind::RareWord)
            && i + 1 == words.len()
            && !w.has_trailing_punct()
            && !w.ends_sentence
            && self.cfg.open_end_min > f32::NEG_INFINITY
        {
            let ended = |core: &str| format!("{}{}.", &text[cut..w.core_start], core);
            let pair = [self.lm.tokenize(&ended(w.core(text))), self.lm.tokenize(&ended(&candidates[k].to))];
            match self.lm.score(&prefix, &pair) {
                Ok(r) => {
                    let lead = r[1].iter().sum::<f32>() - r[0].iter().sum::<f32>() - self.cfg.w_cost * candidates[k].cost;
                    closed = Some(lead);
                    if lead < self.cfg.open_end_min {
                        chosen = None;
                    }
                }
                Err(e) => {
                    self.last_error = Some(e);
                    return None;
                }
            }
        }
        let mut second = None;
        if let Some((k, _)) = chosen
            && self.cfg.second_slack.is_finite()
            && !use_fr
            && matches!(candidates[k].kind, Kind::Spelling | Kind::Set | Kind::RareWord | Kind::RealWord)
        {
            let c = &candidates[k];
            let from = sentence_start(words, i, first);
            let mut prefix2: Vec<Token> = vec![self.lm.start_token()];
            prefix2.extend(self.lm.tokenize(&self.cfg.second_en));
            prefix2.extend(self.lm.tokenize(&text[words[from].start..cut.max(words[from].start)]));
            // (beside the cache: the text the next look needs stays decoded)
            match self.lm.score_aside(&prefix2, &[variants[0].clone(), variants[k + 1].clone()]) {
                Ok(r) => {
                    let lead = r[1].iter().sum::<f32>() - r[0].iter().sum::<f32>() - self.cfg.w_cost * c.cost;
                    let need = self.cfg.margin(c.kind) + if c.kind == Kind::Spelling { self.cfg.k_protect * protect } else { 0.0 };
                    second = Some(lead);
                    if lead < need - self.cfg.second_slack {
                        chosen = None;
                    }
                }
                Err(e) => {
                    self.last_error = Some(e);
                    return None;
                }
            }
        }
        let result = chosen.map(|(k, over)| (w.core_start, w.core_end, candidates[k].to.clone(), candidates[k].kind, over));
        self.looks.push(Look { word_index: i, typed: w.core(text).to_string(), candidates, typed_score: *typed_score, scores: scores.to_vec(), own, protect, chosen: chosen.map(|c| c.0), tokens, typed_own, typed_ntok, ntok, closed, second, first_choice });
        result
    }
}

/// Words typed twice by accident far more often than on purpose. Left out: repeats that are
/// often right, "that that", "is is" (what it is is), "nous nous", "vous vous" (reflexives).
fn is_repeat_candidate(word: &str) -> bool {
    matches!(
        word,
        "the" | "a" | "an" | "to" | "of" | "in" | "on" | "for" | "with" | "and" | "or" | "but" | "are" | "was" | "were"
            | "it" | "he" | "she" | "we" | "they" | "you" | "my" | "your" | "his" | "her" | "our" | "their" | "this"
            | "at" | "by" | "from" | "as" | "be" | "not"
            | "le" | "la" | "les" | "un" | "une" | "des" | "de" | "du" | "et" | "ou" | "à" | "en" | "dans" | "sur" | "pour"
            | "par" | "avec" | "je" | "tu" | "il" | "elle" | "ils" | "elles" | "ce" | "cette" | "ces"
            | "mon" | "ma" | "mes" | "son" | "sa" | "ses" | "ne" | "pas" | "qui" | "que"
    )
}

impl Reviewer<crate::llm::Llama> {
    /// Predict the next 1-2 words after `text` (trailing whitespace trimmed) reusing the KV cache.
    /// `origin`: the text's absolute offset in the field (`left_start`).
    pub fn predict_next(&mut self, text: &str, p_fr: f32, max_words: usize, top_k: usize, origin: usize) -> Vec<(String, f32)> {
        let trimmed = text.trim_end();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let words = split(trimmed);
        let window = if let Some(last) = words.last() {
            let first = left_start(&words, words.len() - 1, self.cfg.max_left_chars, origin);
            &trimmed[words[first].start..last.end]
        } else {
            trimmed
        };
        let use_fr = p_fr >= self.cfg.candidates.fr_min_p;
        let pre_toks = if use_fr {
            if self.pre_fr.0 != self.cfg.preamble_fr {
                self.pre_fr = (self.cfg.preamble_fr.clone(), self.lm.tokenize(&self.cfg.preamble_fr));
            }
            &self.pre_fr.1
        } else {
            if self.pre_en.0 != self.cfg.preamble_en {
                self.pre_en = (self.cfg.preamble_en.clone(), self.lm.tokenize(&self.cfg.preamble_en));
            }
            &self.pre_en.1
        };
        let mut prefix: Vec<Token> = Vec::with_capacity(1 + pre_toks.len() + 64);
        prefix.push(self.lm.start_token());
        prefix.extend_from_slice(pre_toks);
        prefix.extend(self.lm.tokenize(window));
        self.lm.predict_next(&prefix, max_words, top_k).unwrap_or_default()
    }
}

/// The word-pair screen (`Config::pair_screen`): true when no candidate's English word-pair
/// score (the word before, the word after) comes within `t` of the typed word's.
fn pair_screened(engine: &Engine, text: &str, words: &[Word], i: usize, candidates: &[Candidate], t: f32) -> bool {
    let data = engine.data();
    let p = engine.params();
    let lx = &data.lexicon;
    let id = |w: &str| lx.lookup_str(&w.to_lowercase());
    let prev = if i > 0 { id(words[i - 1].core(text)) } else { None };
    let next = words.get(i + 1).and_then(|w| id(w.core(text)));
    let score = |w: u32| engine::correct::lm_logp(data, p, w, prev, 0.0) + next.map_or(0.0, |n| engine::correct::lm_logp(data, p, n, Some(w), 0.0));
    let typed = id(words[i].core(text)).map_or(-30.0, score);
    let mut best = f32::NEG_INFINITY;
    for c in candidates {
        let Some(cid) = id(&c.to) else { return false };
        best = best.max(score(cid) - typed);
    }
    best < t
}

#[cfg(test)]
mod tests {
    #[test]
    fn forms_of_one_word_are_one_word() {
        assert!(same_word("service", "services"));
        assert!(same_word("depart", "departing"));
        assert!(same_word("country", "countries"));
        assert!(same_word("country", "country's"));
        assert!(!same_word("service", "series"));
        assert!(!same_word("this", "his"));
        assert!(!same_word("services", "services"));
    }

    #[test]
    fn ill_is_the_contraction_before_a_bare_verb_only() {
        for w in ["be", "call", "send", "probably", "just"] {
            assert!(super::ill_takes_verb(w), "{w}");
        }
        for w in ["for", "today", "health", "and", "with", "effects"] {
            assert!(!super::ill_takes_verb(w), "{w}");
        }
    }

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
        assert_eq!(decide_split(&cfg, -26.0, &c, &[-18.0], 0.0, Some(&[0.2]), ""), None);
        assert_eq!(decide_split(&cfg, -26.0, &c, &[-18.0], 0.0, Some(&[cfg.own_min + 0.1]), "").map(|g| g.0), Some(0));
        // not measured: the whole score decides
        assert_eq!(decide_split(&cfg, -26.0, &c, &[-18.0], 0.0, None, "").map(|g| g.0), Some(0));
        // the other kinds are read with both sides, as before
        let c = [cand("there", Kind::Set, 0.0)];
        assert_eq!(decide_split(&cfg, -26.0, &c, &[-18.0], 0.0, Some(&[-1.0]), "").map(|g| g.0), Some(0));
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
        assert_eq!(left_start(&w, 7, 600, 0), 0);
        // past it: from the anchor (20), the sentence that starts there
        assert_eq!(left_start(&w, 7, 21, 0), 5);
        // anchor 24 (mid-sentence, no sentence start near): the first word after it
        assert_eq!(left_start(&w, 7, 8, 0), 6);
        // one long sentence: cut at a word
        let long = "a1 a2 a3 a4 a5 a6 a7 a8";
        let lw = split(long);
        assert_eq!(left_start(&lw, 7, 7, 0), 6);
    }

    #[test]
    fn the_left_context_moves_in_steps_not_with_every_word() {
        let mut t = String::new();
        for k in 0..300 {
            t.push_str(&format!("w{k}{} ", if k % 7 == 6 { "." } else { "" }));
        }
        let w = split(&t);
        let mut moves = 0;
        let mut last = 0;
        for i in 0..w.len() {
            let s = left_start(&w, i, 120, 0);
            assert!(w[i].start - w[s].start <= 120, "at most max_chars read");
            assert!(w[i].start <= 120 || w[i].start - w[s].start >= 30, "at least a quarter read");
            if s != last {
                moves += 1;
                last = s;
            }
        }
        // (about 1,700 chars: one move per 60 chars at most)
        assert!(moves <= t.len() / 60 + 1, "{moves} moves");
        // a buffer that drops its first 40 chars: same anchor, read from the same word
        let cut = w.iter().position(|x| x.start >= 40).unwrap();
        let w2 = split(&t[w[cut].start..]);
        let i = 200;
        assert_eq!(w[left_start(&w, i, 120, 0)].start, w[cut].start + w2[left_start(&w2, i - cut, 120, w[cut].start)].start);
    }

    fn test_engine(words: &[&str]) -> Engine {
        use engine::{DataSet, Engine, Params};
        let mut lex = engine::lexicon::LexiconBuilder::default();
        for &w in words {
            lex.add(&engine::lexicon::Row { form: w, lang: engine::lexicon::LANG_EN, fpm: 100.0, flags: 0 });
        }
        let (lf, ls) = lex.finish().unwrap();
        let data = DataSet {
            lexicon: engine::lexicon::Lexicon::open(engine::data::Bytes::Owned(lf), engine::data::Bytes::Owned(ls)).unwrap(),
            symspell: engine::symspell::SymSpell::open(engine::data::Bytes::Owned(engine::symspell::SymSpellBuilder::default().finish())).unwrap(),
            accent: engine::accent::AccentIndex::open(engine::data::Bytes::Owned(engine::accent::AccentBuilder::default().finish())).unwrap(),
            lm_en: engine::lm::BigramLm::open(engine::data::Bytes::Owned(engine::lm::LmBuilder::new(8).finish()), "lm_en").unwrap(),
            lm_fr: engine::lm::BigramLm::open(engine::data::Bytes::Owned(engine::lm::LmBuilder::new(8).finish()), "lm_fr").unwrap(),
            lid: engine::lid::CharLid::open(engine::data::Bytes::Owned(engine::lid::LidBuilder::default().finish())).unwrap(),
            corpus: engine::data::HashIndex::open(engine::data::Bytes::Owned(engine::data::HashIndexBuilder::default().finish(0.75)), "corpus").unwrap(),
        };
        Engine::new(data, Params::default())
    }

    #[test]
    fn stage_one_short_circuits_single_and_multi_token_family_looks() {
        use std::cell::Cell;
        struct MockLm {
            next_calls: Cell<usize>,
            score_calls: Cell<usize>,
            multi_token_cand: bool,
        }
        impl Lm for MockLm {
            fn tokenize(&self, text: &str) -> Vec<Token> {
                if self.multi_token_cand && text.contains("dogs") {
                    vec![10, 11]
                } else {
                    vec![1]
                }
            }
            fn score(&mut self, _prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
                self.score_calls.set(self.score_calls.get() + 1);
                Ok(variants.iter().map(|v| vec![-1.0; v.len()]).collect())
            }
            fn start_token(&self) -> Token {
                0
            }
            fn has_fast_next(&self) -> bool {
                true
            }
            fn score_next(&mut self, _prefix: &[Token], tokens: &[Token]) -> Result<Vec<f32>, String> {
                self.next_calls.set(self.next_calls.get() + 1);
                Ok(vec![-1.0; tokens.len()])
            }
        }
        let eng = test_engine(&["the", "dog", "dogs", "ran", "away"]);
        let env = Env::default();

        // Single-token: Stage 1 uses score_next, never calls Stage-2 score()
        let mut r1 = Reviewer::new(MockLm { next_calls: Cell::new(0), score_calls: Cell::new(0), multi_token_cand: false }, Config { number_cue: false, ..Config::default() });
        let fixes1 = r1.review_range(&eng, "the dog ran away", &env, 1..2);
        assert!(fixes1.is_empty());
        assert_eq!(r1.lm().next_calls.get(), 1);
        assert_eq!(r1.lm().score_calls.get(), 0);

        // Multi-token: Stage 1 uses 1 score() call on alone_variants, never calls Stage-2 right-context score()
        let mut r2 = Reviewer::new(MockLm { next_calls: Cell::new(0), score_calls: Cell::new(0), multi_token_cand: true }, Config { number_cue: false, ..Config::default() });
        let fixes2 = r2.review_range(&eng, "the dog ran away", &env, 1..2);
        assert!(fixes2.is_empty());
        assert_eq!(r2.lm().next_calls.get(), 0);
        assert_eq!(r2.lm().score_calls.get(), 1);
    }

    #[test]
    fn duplicate_function_word_is_deleted_but_had_had_stays() {
        struct RepeatLm;
        impl Lm for RepeatLm {
            fn tokenize(&self, text: &str) -> Vec<Token> {
                text.split_whitespace().map(|w| if w == "the" { 2 } else { 1 }).collect()
            }
            fn score(&mut self, _prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
                // Deleting the duplicate word (shorter variant) scores 8 nats higher
                Ok(variants.iter().map(|v| if v.len() <= 1 { vec![-2.0] } else { vec![-10.0] }).collect())
            }
            fn start_token(&self) -> Token {
                0
            }
        }
        let eng = test_engine(&["the", "dog", "had", "a", "bone"]);
        let env = Env::default();
        let mut r = Reviewer::new(RepeatLm, Config::default());
        let fixes = r.review_range(&eng, "the the dog", &env, 1..2);
        assert_eq!(fixes.len(), 1);
        assert_eq!(fixes[0].to, "");
        assert_eq!(&"the the dog"[fixes[0].start..fixes[0].end], " the");
        let keep_had = r.review_range(&eng, "she had had a bone", &env, 2..3);
        assert!(keep_had.is_empty());
        // (nothing after the repeat to judge by: left)
        assert!(r.review_range(&eng, "the dog the the", &env, 3..4).is_empty());
        // (repeats that are often right: left)
        let eng = test_engine(&["nous", "sommes", "vus", "that", "was", "fine"]);
        assert!(r.review_range(&eng, "nous nous sommes vus", &env, 1..2).is_empty());
        assert!(r.review_range(&eng, "that that was fine", &env, 1..2).is_empty());
    }
}
