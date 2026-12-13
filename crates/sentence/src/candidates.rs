//! What a word could have been meant to be: the alternatives the language model will weigh.
//! Spelling candidates come from the engine (`Engine::explain`, never reinvented here); the
//! real-word alternatives come from the table in `confusion.rs`; and a rare word one keystroke
//! from a very frequent one (`tha`: that, than, the) gets those neighbours, looked up in the
//! engine's lexicon. This file is the only one that reads the engine.
//!
//! Rules that end the story before any candidate: a gate of the engine (password and code
//! fields, URLs, digits, symbols, ALL-CAPS, inner capitals, the user's own words, window words),
//! a capital where no sentence starts (a name), and a word the engine itself would change (the
//! engine owns it).
//! Pure parts (tested): `neighbours`; with the data files: `tests/with_data.rs`.

use std::collections::HashSet;

use engine::gates::Gate;
use engine::keyboard::KeyboardModel;
use engine::lexicon::{LANG_EN, LANG_FR};
use engine::correct::Src;
use engine::token::strip_accent;
use engine::{Context, Decision, Engine, FieldKind, Layout};

use crate::confusion::{self, Confusions, Kind, Lang};
use crate::family::Families;
use crate::words::{Shape, Word, fold, recase, shape};

/// What the app knows about the field (the same things it tells the engine).
#[derive(Clone, Copy, Debug)]
pub struct Env<'a> {
    pub field: FieldKind,
    pub layout: Layout,
    pub p_fr_prior: Option<f32>,
    pub window_words: Option<&'a HashSet<u64>>,
    pub app: Option<&'a str>,
    /// Where the text starts in the field, in chars (`review::left_start`).
    pub origin: usize,
}

impl Default for Env<'_> {
    fn default() -> Self {
        Env { field: FieldKind::Text, layout: Layout::UsIntl, p_fr_prior: None, window_words: None, app: None, origin: 0 }
    }
}

/// The knobs of candidate generation.
#[derive(Clone, Debug)]
pub struct CandidateParams {
    /// P(French) at or above which the French lines of the table apply; at or below
    /// `1 - fr_min_p` the English ones. Between the two, no table line applies.
    pub fr_min_p: f32,
    /// Engine spelling candidates kept (best gains first).
    pub max_spelling: usize,
    /// No spelling candidate at or above this protection score (the engine's "looks like a name").
    pub max_protect: f32,
    /// A known word is "rare" below this frequency per million...
    pub rare_max_fpm: f32,
    /// ...and its neighbours must reach this one, and this many times the word's own.
    pub rare_min_neighbour_fpm: f32,
    pub rare_min_ratio: f32,
    /// Letters of a rare word that gets neighbours (longer rare words are real words).
    pub rare_max_len: usize,
    /// A two-letter English word below this frequency (lo, ow) gets its neighbours that reach
    /// `two_min_neighbour_fpm` and `two_min_ratio` times its own: "a lo of" -> "a lot of".
    pub two_max_fpm: f32,
    pub two_min_neighbour_fpm: f32,
    pub two_min_ratio: f32,
    /// A verb form proposed by the agreement rule must reach this English frequency.
    pub agree_min_fpm: f32,
    /// When the engine has no candidate for an unknown word (or only accent readings), the
    /// words one edit away that reach this frequency are offered.
    pub fallback_min_fpm: f32,
    pub fallback_max_len: usize,
    /// Look at words in French (or mixed) text at all. The app ships English first: off there
    /// until French is safe (docs/research/M3-sentence.md §5).
    pub french: bool,
    /// Offer the other forms of a known word (`family.rs`): English / French.
    pub family_en: bool,
    pub family_fr: bool,
    /// At most this many family forms per word (number partners first, then the most frequent).
    pub family_max: usize,
    /// A family form must reach this frequency per million in its language.
    pub family_min_fpm: f32,
    pub family_min_fpm_fr: f32,
    /// Offer a / an when the next word starts with the other kind of letter.
    pub article: bool,
    /// Offer the engine's real-word alternatives (`Engine::real_word_alternatives`) whose
    /// log-likelihood ratio over the typed word reaches this (off when infinite).
    pub real_word_min_llr: f32,
}

impl Default for CandidateParams {
    fn default() -> Self {
        CandidateParams { fr_min_p: 0.6, max_spelling: 4, max_protect: 0.5, rare_max_fpm: 1.5, rare_min_neighbour_fpm: 150.0, rare_min_ratio: 300.0, rare_max_len: 4, two_max_fpm: 30.0, two_min_neighbour_fpm: 100.0, two_min_ratio: 20.0, agree_min_fpm: 1.0, fallback_min_fpm: 20.0, fallback_max_len: 7, french: true, family_en: true, family_fr: true, family_max: 4, family_min_fpm: 1.0, family_min_fpm_fr: 0.5, article: true, real_word_min_llr: 0.0 }
    }
}

/// One alternative: the text that would replace the word's core, already in the typed casing.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub to: String,
    pub kind: Kind,
    /// The keyboard cost of typing the word for this candidate (0 for table alternatives: the
    /// slip is in the head, not in the fingers). Natural-log units, the engine's.
    pub cost: f32,
}

/// The alternatives of one word, and what the engine said about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proposal {
    pub candidates: Vec<Candidate>,
    /// The engine's protection score (0 when the word is known).
    pub protect: f32,
    pub known: bool,
    pub p_fr: f32,
}

/// Why a word gets no second look (for dumps and tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Empty,
    Gate(Gate),
    /// ALL-CAPS or inner capitals
    Shape,
    /// a capital where no sentence starts
    Name,
    /// the engine changes this word by itself
    EngineOwns,
    NoCandidate,
    /// French or mixed text while `CandidateParams::french` is off
    Language,
}

/// The engine gates that still allow *table* alternatives: two-letter words (to, a, on, et),
/// contractions (it's, you're) and corpus-frequent non-dictionary forms (dont, im). Every other
/// gate, present or future, ends the story.
fn gate_allows_table(g: Gate) -> bool {
    matches!(g, Gate::Short | Gate::InnerApostrophe | Gate::CorpusWord)
}

/// The alternatives of word `i` of `text`.
pub fn propose(engine: &Engine, table: &Confusions, families: &Families, kb: &KeyboardModel, p: &CandidateParams, text: &str, words: &[Word], i: usize, env: &Env) -> Result<Proposal, Skip> {
    let w = words[i];
    let core = w.core(text);
    if core.is_empty() {
        return Err(Skip::Empty);
    }
    let sh = shape(core);
    if sh == Shape::Other {
        return Err(Skip::Shape);
    }
    let mut ctx = Context::new(&text[..w.core_start], core);
    ctx.boundary = text[w.core_end..].chars().next().unwrap_or(' ');
    ctx.layout = env.layout;
    ctx.field = env.field;
    ctx.window_words = env.window_words;
    ctx.app = env.app;
    ctx.p_fr_prior = env.p_fr_prior;
    let (decision, trace) = engine.explain(&ctx);
    if let Some(g) = trace.gate
        && !gate_allows_table(g)
    {
        return Err(Skip::Gate(g));
    }
    if sh == Shape::Capitalised && !trace.sentence_start {
        return Err(Skip::Name);
    }
    if let Decision::Replace { text: fixed, .. } = &decision
        && fold(fixed) != fold(core)
    {
        return Err(Skip::EngineOwns);
    }

    if !p.french && trace.p_fr > 1.0 - p.fr_min_p {
        return Err(Skip::Language);
    }
    let lex = &engine.data().lexicon;
    let folded = fold(core);
    let lang = if trace.p_fr >= p.fr_min_p {
        Some(Lang::Fr)
    } else if trace.p_fr <= 1.0 - p.fr_min_p {
        Some(Lang::En)
    } else {
        None
    };
    let mut out: Vec<Candidate> = Vec::new();
    let prev = if i > 0 && !words[i - 1].has_trailing_punct() { fold(words[i - 1].core(text)) } else { String::new() };
    let mut add = |to: &str, kind: Kind, cost: f32| {
        let to = recase(core, to);
        // (capitals often go without their accent, "A vrai dire": the model likes both, and
        // taking an accent off a capital is never a repair)
        let strips_capital_accent = sh == Shape::Capitalised && to != core && core.chars().map(strip_accent).eq(to.chars());
        if to != core && !strips_capital_accent && !to.contains(char::is_whitespace) && !out.iter().any(|c: &Candidate| c.to == to) {
            out.push(Candidate { to, kind, cost });
        }
    };

    // 1. the table
    if let Some(lang) = lang
        && !table.is_kept(&folded, &prev, lang)
    {
        for alt in table.alternatives(&folded, lang) {
            add(&alt.to, alt.kind, 0.0);
        }
    }
    // 2. agreement: the verb right after a subject pronoun
    if lang == Some(Lang::En) && !prev.is_empty() {
        let is_word = |form: &str| lex.lookup_str(form).is_some_and(|id| lex.lang(id) & LANG_EN != 0 && lex.fpm_en(id) >= p.agree_min_fpm);
        let mut forms = Vec::new();
        table.agreement(&prev, &folded, &is_word, &mut forms);
        for f in forms {
            add(&f, Kind::Agreement, 0.0);
        }
    }
    // 3. French -er / -é
    if lang == Some(Lang::Fr)
        && sh == Shape::Lower
        && trace.known
        && let Some(alt) = confusion::participle(&folded)
        && lex.lookup_str(&alt).is_some_and(|id| lex.lang(id) & LANG_FR != 0)
    {
        add(&alt, Kind::Participle, 0.0);
    }
    // 3b. a / an before the other kind of sound (the model knows "an hour", "a user")
    if lang == Some(Lang::En)
        && p.article
        && !w.has_trailing_punct()
        && let Some(next_word) = words.get(i + 1).map(|n| n.core(text))
        && let Some(next) = next_word.chars().next()
        && next.is_ascii_alphabetic()
    {
        let next_lc = next_word.to_ascii_lowercase();
        let silent_h = matches!(
            next_lc.as_str(),
            "hour" | "hours" | "hourly" | "honest" | "honestly" | "honesty" | "honor" | "honour"
                | "honors" | "honours" | "honorable" | "honourable" | "heir" | "heirs" | "heiress"
        );
        let consonant_u = matches!(
            next_lc.as_str(),
            "user" | "users" | "use" | "used" | "useful" | "useless" | "usual" | "usually"
                | "unit" | "units" | "union" | "unions" | "unique" | "united" | "university"
                | "universities" | "universal" | "uniform" | "uniforms" | "unicorn" | "uranium"
                | "utensil" | "utensils" | "utility" | "utilities" | "euro" | "euros" | "european"
                | "eulogy" | "euphemism" | "one" | "once" | "ones"
        );
        let vowel = (matches!(next.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u') || silent_h) && !consonant_u;
        if folded == "a" && vowel {
            add("an", Kind::Set, 0.0);
        } else if folded == "an" && !vowel {
            add("a", Kind::Set, 0.0);
        }
    }
    // 3c. the other forms of the same word (dog / dogs, walk / walked, petit / petite): for a
    // word the dictionaries know, the engine's own fix of a typo included. Never the first word
    // of a sentence: what a form agrees with comes before it, and nothing does there
    if !trace.sentence_start && trace.gate.is_none_or(|g| matches!(g, Gate::Short | Gate::InnerApostrophe)) {
        let members = match lang {
            Some(Lang::En) if p.family_en => {
                let fpm = |f: &str| lex.lookup_str(f).filter(|&id| lex.lang(id) & LANG_EN != 0).map(|id| lex.fpm_en(id));
                // (a two-letter word is gated before the engine looks it up: ask the lexicon)
                if fpm(&folded).is_some() { families.english(&folded, &fpm, p.family_min_fpm) } else { Vec::new() }
            }
            Some(Lang::Fr) if p.family_fr => {
                let fpm = |f: &str| lex.lookup_str(f).filter(|&id| lex.lang(id) & LANG_FR != 0).map(|id| lex.fpm_fr(id));
                // (the typed form must be a French word itself: "j'aime" is "aime")
                let tail = folded.rsplit('\'').next().unwrap_or("");
                if fpm(tail).is_some() { families.french(&folded, &fpm, p.family_min_fpm_fr) } else { Vec::new() }
            }
            _ => Vec::new(),
        };
        for m in members.into_iter().take(p.family_max) {
            add(&m.to, m.kind, 0.0);
        }
    }
    let typed: Vec<char> = folded.chars().collect();
    let cost_of = |cand: &str| kb.align(&cand.chars().collect::<Vec<char>>(), &typed).cost;
    // 4. the engine's spelling candidates for a word it does not know and left alone
    let fpm = |id: u32| match lang {
        Some(Lang::En) => lex.fpm_en(id),
        Some(Lang::Fr) => lex.fpm_fr(id),
        None => lex.fpm_en(id).max(lex.fpm_fr(id)),
    };
    let near = |floor: f32| -> Vec<String> {
        let mut near: Vec<(String, f32)> = neighbours(&folded).into_iter().filter_map(|n| lex.lookup_str(&n).map(|id| (n, fpm(id)))).filter(|(_, f)| *f >= floor).collect();
        near.sort_by(|a, b| b.1.total_cmp(&a.1));
        near.into_iter().take(p.max_spelling).map(|(n, _)| n).collect()
    };
    let ascii = typed.iter().all(|c| c.is_ascii_lowercase());
    if !trace.known && trace.gate.is_none() && sh == Shape::Lower && trace.protect < p.max_protect && typed.iter().all(|c| c.is_alphabetic()) {
        let mut cands: Vec<&(String, u8, f32, Src)> = trace.candidates.iter().filter(|c| c.1 <= 2).collect();
        cands.sort_by(|a, b| b.2.total_cmp(&a.2));
        // (in French text the engine offers only the accent readings of a skeleton: "neve" gets
        // "névé" and never "never"; the frequent one-edit words fill that gap)
        if ascii && typed.len() >= 3 && typed.len() <= p.fallback_max_len && cands.iter().all(|c| c.3 == Src::Accent) {
            for n in near(p.fallback_min_fpm) {
                add(&n, Kind::Spelling, cost_of(&n));
            }
        }
        for c in cands.into_iter().take(p.max_spelling) {
            add(&c.0, Kind::Spelling, cost_of(&c.0));
        }
    }
    // 5. a rare short word next to very frequent ones
    if trace.known && trace.gate.is_none() && sh == Shape::Lower && typed.len() >= 3 && typed.len() <= p.rare_max_len && ascii {
        let own = lex.lookup_str(&folded).map_or(0.0, fpm);
        if own < p.rare_max_fpm {
            for n in near(p.rare_min_neighbour_fpm.max(own * p.rare_min_ratio)) {
                add(&n, Kind::RareWord, cost_of(&n));
            }
        }
    }
    // 5b. a rare or mistyped two-letter English word (the engine leaves every two-letter word alone):
    // a letter dropped or hit next to its key ("a lo of" -> "a lot of", "yu" -> "you"); the model decides
    if lang == Some(Lang::En) && sh == Shape::Lower && typed.len() == 2 && ascii && trace.gate.is_none_or(|g| g == Gate::Short) {
        let fpm_en = |f: &str| lex.lookup_str(f).filter(|&id| lex.lang(id) & LANG_EN != 0).map(|id| lex.fpm_en(id));
        let own = fpm_en(&folded).unwrap_or(0.0);
        if own < p.two_max_fpm {
            let floor = p.two_min_neighbour_fpm.max(own * p.two_min_ratio);
            let mut near: Vec<(String, f32)> = neighbours(&folded).into_iter().filter_map(|n| fpm_en(&n).map(|f| (n, f))).filter(|(_, f)| *f >= floor).collect();
            near.sort_by(|a, b| b.1.total_cmp(&a.1));
            let kind = if own == 0.0 { Kind::Spelling } else { Kind::RareWord };
            for (n, _) in near.into_iter().take(8) {
                add(&n, kind, cost_of(&n));
            }
        }
    }
    // 6. a known word one slip from the word its neighbours want (the engine's real-word scan,
    // with the next word read: the engine takes only the sure ones itself)
    if lang == Some(Lang::En) && trace.known && trace.gate.is_none() && sh == Shape::Lower && p.real_word_min_llr.is_finite() {
        let mut c2 = Context::new(&text[..w.core_start], core);
        c2.layout = env.layout;
        c2.p_fr_prior = env.p_fr_prior;
        c2.after = &text[w.core_end..];
        for (alt, _) in engine.real_word_alternatives(&c2, p.real_word_min_llr).into_iter().take(4) {
            add(&alt, Kind::RealWord, cost_of(&alt));
        }
    }
    if out.is_empty() {
        return Err(Skip::NoCandidate);
    }
    Ok(Proposal { candidates: out, protect: if trace.known { 0.0 } else { trace.protect }, known: trace.known, p_fr: trace.p_fr })
}

/// Every string one edit away from an ASCII lowercase `word` (delete, swap, replace, insert),
/// without the word itself and without duplicates.
pub fn neighbours(word: &str) -> Vec<String> {
    let w: Vec<char> = word.chars().collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let mut push = |v: Vec<char>| {
        let s: String = v.into_iter().collect();
        if s != word && !s.is_empty() && seen.insert(s.clone()) {
            out.push(s);
        }
    };
    for i in 0..w.len() {
        let mut d = w.clone();
        d.remove(i);
        push(d);
        if i + 1 < w.len() {
            let mut t = w.clone();
            t.swap(i, i + 1);
            push(t);
        }
        for c in 'a'..='z' {
            let mut r = w.clone();
            r[i] = c;
            push(r);
        }
    }
    for i in 0..=w.len() {
        for c in 'a'..='z' {
            let mut ins = w.clone();
            ins.insert(i, c);
            push(ins);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_hold_the_one_edit_words() {
        let n = neighbours("tha");
        for want in ["that", "than", "the", "ha", "th", "hta", "tah", "thai"] {
            assert!(n.iter().any(|x| x == want), "{want}");
        }
        assert!(!n.iter().any(|x| x == "tha"));
        let unique: HashSet<&String> = n.iter().collect();
        assert_eq!(unique.len(), n.len());
    }

    #[test]
    fn only_three_gates_let_the_table_through() {
        assert!(gate_allows_table(Gate::Short));
        assert!(gate_allows_table(Gate::InnerApostrophe));
        assert!(gate_allows_table(Gate::CorpusWord));
        for g in [Gate::Field, Gate::Digit, Gate::Symbol, Gate::InnerDot, Gate::InternalCapitals, Gate::AllCaps, Gate::Code, Gate::Quote, Gate::AfterTitle, Gate::PersonalWord, Gate::SessionWord, Gate::AppWord, Gate::WindowWord, Gate::TooLong] {
            assert!(!gate_allows_table(g), "{g:?}");
        }
    }
}
