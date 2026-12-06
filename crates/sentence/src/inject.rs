//! Builds the sentence-level test set: takes clean sentences and puts one error in each, of a
//! known type at a known word, so the bench can say which errors the second look repairs and
//! how often it changes a word that was right. Errors: keyboard slips (a neighbouring key, two
//! letters swapped, a letter dropped or doubled), an extra neighbouring key (to -> tyo), a swap
//! inside a confusion set, a dropped apostrophe, a verb agreement slip, and the French
//! homophones and -er / -é endings. Deterministic: the same seed gives the same set.
//! Pure parts (tested): everything (the lexicon comes in as closures).

use crate::confusion::{Confusions, Kind, Lang, bare_forms, participle, third_person};
use crate::family::{Families, ed_forms, ing_forms};
use crate::words::{Shape, Word, fold, recase, shape, split};

/// xorshift64*: small, seedable, good enough to shuffle test rows.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number in 0..n (n > 0).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() >> 11) as usize % n.max(1)
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// The error types of the set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ErrorType {
    SlipLong,
    SlipShort,
    ExtraKey,
    Confusion,
    Apostrophe,
    Agreement,
    FrHomophone,
    FrParticiple,
    /// subject and verb that do not agree, the subject not a pronoun right before: the dogs barks
    EnSva,
    /// noun number after a determiner or a number: two dog, a dogs
    EnNumber,
    /// a present form in a sentence with a past marker: yesterday I walk
    EnTense,
    /// a present form in a sentence whose other verb is past: he came home and sleep (noisy:
    /// some of these are good English, "he said he likes it")
    EnTenseSeq,
    /// have / be + the wrong verb form: has finish, have went, is go
    EnParticiple,
    /// French noun number after a determiner: les enfant, une maisons
    FrNumber,
    /// French adjective agreement: elle est petit, une petit maison
    FrAdjective,
    /// French verb person: ils mange, tu mange, je fait
    FrVerb,
    /// French participle with être: elle est allé
    FrEtre,
}

impl ErrorType {
    pub const ALL: [ErrorType; 17] = [
        ErrorType::SlipLong,
        ErrorType::SlipShort,
        ErrorType::ExtraKey,
        ErrorType::Confusion,
        ErrorType::Apostrophe,
        ErrorType::Agreement,
        ErrorType::FrHomophone,
        ErrorType::FrParticiple,
        ErrorType::EnSva,
        ErrorType::EnNumber,
        ErrorType::EnTense,
        ErrorType::EnTenseSeq,
        ErrorType::EnParticiple,
        ErrorType::FrNumber,
        ErrorType::FrAdjective,
        ErrorType::FrVerb,
        ErrorType::FrEtre,
    ];

    /// The grammar types (`grammar_sites`; the others come from `sites`).
    pub fn is_grammar(self) -> bool {
        matches!(self, ErrorType::EnSva | ErrorType::EnNumber | ErrorType::EnTense | ErrorType::EnTenseSeq | ErrorType::EnParticiple | ErrorType::FrNumber | ErrorType::FrAdjective | ErrorType::FrVerb | ErrorType::FrEtre)
    }

    pub fn name(self) -> &'static str {
        match self {
            ErrorType::SlipLong => "slip-long",
            ErrorType::SlipShort => "slip-short",
            ErrorType::ExtraKey => "extra-key",
            ErrorType::Confusion => "confusion",
            ErrorType::Apostrophe => "apostrophe",
            ErrorType::Agreement => "agreement",
            ErrorType::FrHomophone => "fr-homophone",
            ErrorType::FrParticiple => "fr-participle",
            ErrorType::EnSva => "en-sva",
            ErrorType::EnNumber => "en-number",
            ErrorType::EnTense => "en-tense",
            ErrorType::EnTenseSeq => "en-tense-seq",
            ErrorType::EnParticiple => "en-participle",
            ErrorType::FrNumber => "fr-number",
            ErrorType::FrAdjective => "fr-adj",
            ErrorType::FrVerb => "fr-verb",
            ErrorType::FrEtre => "fr-pp-etre",
        }
    }

    pub fn parse(s: &str) -> Option<ErrorType> {
        ErrorType::ALL.into_iter().find(|t| t.name() == s)
    }
}

const ROWS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];

/// The keys next to an ASCII letter on a QWERTY board (same row, and the rows above and below).
pub fn adjacent(c: char) -> Vec<char> {
    let mut out = Vec::new();
    for (r, row) in ROWS.iter().enumerate() {
        let Some(x) = row.find(c) else { continue };
        let keys: Vec<char> = row.chars().collect();
        if x > 0 {
            out.push(keys[x - 1]);
        }
        if x + 1 < keys.len() {
            out.push(keys[x + 1]);
        }
        // (each row sits half a key to the right of the one above)
        if r > 0 {
            let up: Vec<char> = ROWS[r - 1].chars().collect();
            out.extend([x, x + 1].iter().filter_map(|&k| up.get(k).copied()));
        }
        if r + 1 < ROWS.len() {
            let down: Vec<char> = ROWS[r + 1].chars().collect();
            out.extend([x.wrapping_sub(1), x].iter().filter_map(|&k| down.get(k).copied()));
        }
    }
    out
}

/// One keyboard slip in a lowercase word: a neighbouring key, two letters swapped, a letter
/// dropped, a letter doubled. The first letter is kept (most slips are inside the word).
pub fn slip(word: &str, rng: &mut Rng) -> Option<String> {
    let w: Vec<char> = word.chars().collect();
    if w.len() < 3 {
        return None;
    }
    for _ in 0..12 {
        let i = 1 + rng.below(w.len() - 1);
        let mut v = w.clone();
        match rng.below(4) {
            0 => {
                let adj = adjacent(w[i]);
                if adj.is_empty() {
                    continue;
                }
                v[i] = adj[rng.below(adj.len())];
            }
            1 => {
                if i + 1 >= w.len() || w[i] == w[i + 1] {
                    continue;
                }
                v.swap(i, i + 1);
            }
            2 => {
                v.remove(i);
            }
            _ => v.insert(i, w[i]),
        }
        if v != w {
            return Some(v.into_iter().collect());
        }
    }
    None
}

/// An extra key next to one of the word's letters, typed with it: to -> tyo, the -> thje.
pub fn extra_key(word: &str, rng: &mut Rng) -> Option<String> {
    let w: Vec<char> = word.chars().collect();
    for _ in 0..12 {
        let i = rng.below(w.len().max(1));
        let adj = adjacent(*w.get(i)?);
        if adj.is_empty() {
            continue;
        }
        let key = adj[rng.below(adj.len())];
        let mut v = w.clone();
        // (after the first letter: the first key of a word is rarely the wrong one)
        let at = if i == 0 || rng.below(2) == 0 { i + 1 } else { i };
        v.insert(at, key);
        return Some(v.into_iter().collect());
    }
    None
}

/// What the builder needs to know about words.
pub struct Lexicon<'a> {
    /// The form (lowercase) is a word of either language.
    pub known: &'a dyn Fn(&str) -> bool,
    /// The form is an English word frequent enough to be a verb form worth proposing.
    pub english: &'a dyn Fn(&str) -> bool,
    /// The form is a French word.
    pub french: &'a dyn Fn(&str) -> bool,
}

/// One possible error: the word index, the type, and the core as it would be typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub word: usize,
    pub kind: ErrorType,
    pub typed: String,
}

/// Every error this sentence can carry (one per word and type; the slips are drawn from `rng`).
pub fn sites(sentence: &str, lang: Lang, table: &Confusions, lex: &Lexicon, rng: &mut Rng) -> Vec<Site> {
    let words = split(sentence);
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let core = w.core(sentence);
        if core.is_empty() {
            continue;
        }
        let sh = shape(core);
        // a capital inside a sentence is a name: never a test word
        if sh == Shape::Other || (sh == Shape::Capitalised && i > 0 && !words[i - 1].ends_sentence) {
            continue;
        }
        let folded = fold(core);
        let mut add = |kind: ErrorType, typed: String| {
            if typed != core {
                out.push(Site { word: i, kind, typed });
            }
        };
        // the table, backwards: the clean word is the intended one
        let set_kind = if lang == Lang::En { ErrorType::Confusion } else { ErrorType::FrHomophone };
        let alts: Vec<&str> = table.alternatives(&folded, lang).iter().filter(|a| a.kind == Kind::Set).map(|a| a.to.as_str()).collect();
        if !alts.is_empty() {
            add(set_kind, recase(core, alts[rng.below(alts.len())]));
        }
        if lang == Lang::En {
            let mut bare: Vec<&str> = table.entries(Lang::En).filter(|(_, alts)| alts.iter().any(|a| a.kind == Kind::Apostrophe && fold(&a.to) == folded)).map(|(k, _)| k).collect();
            bare.sort_unstable();
            if let Some(b) = bare.first() {
                add(ErrorType::Apostrophe, recase(core, b));
            }
            if i > 0 && !words[i - 1].has_trailing_punct() && sh == Shape::Lower {
                let prev = fold(words[i - 1].core(sentence));
                let wrong: Vec<String> = if table.is_subj3(&prev) {
                    let mut v = bare_forms(&folded);
                    v.extend(agreement_partner(table, &prev, &folded, lex));
                    v
                } else if table.is_subjn(&prev) {
                    let mut v = third_person(&folded);
                    v.extend(agreement_partner(table, &prev, &folded, lex));
                    v
                } else {
                    Vec::new()
                };
                // kept only when the rule would propose the clean word back
                for cand in wrong {
                    let mut back = Vec::new();
                    table.agreement(&prev, &cand, lex.english, &mut back);
                    if (lex.english)(&cand) && back.contains(&folded) {
                        add(ErrorType::Agreement, cand);
                        break;
                    }
                }
            }
        }
        if lang == Lang::Fr
            && sh == Shape::Lower
            && (lex.french)(&folded)
            && let Some(alt) = participle(&folded)
            && (lex.french)(&alt)
        {
            add(ErrorType::FrParticiple, alt);
        }
        // keyboard slips: lowercase ASCII words only (the board above is ASCII)
        if sh == Shape::Lower && core.chars().all(|c| c.is_ascii_lowercase()) && (lex.known)(&folded) {
            let n = core.len();
            let draw = |f: &dyn Fn(&str, &mut Rng) -> Option<String>, rng: &mut Rng| (0..6).find_map(|_| f(core, rng).filter(|t| !(lex.known)(t)));
            if n >= 3 {
                let kind = if n >= 5 { ErrorType::SlipLong } else { ErrorType::SlipShort };
                if let Some(t) = draw(&slip, rng) {
                    add(kind, t);
                }
            }
            if (2..=5).contains(&n)
                && let Some(t) = draw(&extra_key, rng)
            {
                add(ErrorType::ExtraKey, t);
            }
        }
    }
    out
}

/// The irregular partner of a verb form (do / does, have / has), tried both ways.
fn agreement_partner(table: &Confusions, prev: &str, word: &str, lex: &Lexicon) -> Vec<String> {
    // the table answers "what should `x` be after `prev`"; the wrong form is the one whose
    // answer is `word`: ask with the other kind of subject
    let other = if table.is_subj3(prev) { "they" } else { "it" };
    let mut v = Vec::new();
    table.agreement(other, word, lex.english, &mut v);
    v
}

// --- grammar errors ------------------------------------------------------------------------
// The lexicon has no part of speech, so a site is found by its neighbours: a determiner before
// a noun, a subject before a verb, an auxiliary before a participle. The clean sentence is
// taken as right; the typed form is another form of the same word that is wrong there.

/// Frequencies per million of a lowercase form, when the lexicon knows it in that language.
pub struct GrammarLex<'a> {
    pub en: &'a dyn Fn(&str) -> Option<f32>,
    pub fr: &'a dyn Fn(&str) -> Option<f32>,
}

const EN_SUBJECTS: [&str; 7] = ["i", "you", "we", "they", "he", "she", "it"];
const EN_AUX: [&str; 26] = ["to", "will", "would", "can", "could", "shall", "should", "may", "might", "must", "do", "does", "did", "don't", "doesn't", "didn't", "won't", "can't", "couldn't", "wouldn't", "shouldn't", "let", "lets", "let's", "not", "and"];
const EN_DET: [&str; 28] = ["the", "a", "an", "this", "that", "these", "those", "my", "your", "his", "her", "its", "our", "their", "some", "any", "no", "every", "each", "of", "in", "on", "at", "for", "with", "by", "two", "three"];
const EN_PLURAL_DET: [&str; 15] = ["two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "many", "several", "few", "these", "those", "both"];
const EN_SINGULAR_DET: [&str; 6] = ["a", "an", "one", "each", "every", "another"];
/// After a noun: the word before them closes a noun phrase.
const EN_AFTER_NOUN: [&str; 22] = ["of", "in", "on", "at", "for", "with", "to", "and", "is", "was", "that", "who", "which", "from", "by", "but", "or", "has", "had", "will", "would", "can"];
const EN_HAVE: [&str; 11] = ["have", "has", "had", "having", "haven't", "hasn't", "hadn't", "i've", "you've", "we've", "they've"];
const EN_BE: [&str; 17] = ["am", "is", "are", "was", "were", "be", "been", "i'm", "you're", "he's", "she's", "it's", "we're", "they're", "isn't", "aren't", "wasn't"];
const EN_MID_ADVERBS: [&str; 12] = ["never", "already", "just", "not", "always", "ever", "also", "still", "really", "only", "recently", "finally"];
const EN_PAST_AFTER_LAST: [&str; 9] = ["night", "week", "year", "month", "time", "summer", "winter", "weekend", "evening"];
/// Regular verbs common enough in the sentences to carry agreement tests (the irregular ones
/// come from the family table).
const EN_VERBS: [&str; 60] = [
    "want", "need", "like", "look", "seem", "work", "live", "love", "play", "try", "ask", "call", "turn", "start", "help", "talk", "move", "believe", "happen", "include", "continue", "change", "watch", "follow", "stop", "open", "walk", "remember", "stay", "wait", "die", "reach", "kill", "remain", "suggest",
    "raise", "appear", "expect", "decide", "hate", "enjoy", "belong", "exist", "depend", "agree", "listen", "arrive", "cry", "laugh", "smile", "rain", "sound", "taste", "smell", "study", "visit", "use", "close", "finish", "cook",
];

const FR_PLURAL_DET: [&str; 21] = ["les", "des", "ces", "mes", "tes", "ses", "nos", "vos", "leurs", "plusieurs", "quelques", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix", "aux"];
const FR_SINGULAR_DET: [&str; 11] = ["un", "une", "cette", "cet", "chaque", "mon", "ma", "ton", "ta", "notre", "votre"];
const FR_FEMININE_DET: [&str; 6] = ["une", "la", "cette", "ma", "ta", "sa"];
const FR_MASCULINE_DET: [&str; 2] = ["un", "ce"];
const FR_ETRE_SINGULAR: [&str; 4] = ["est", "était", "sera", "serait"];
const FR_ETRE_PLURAL: [&str; 4] = ["sont", "étaient", "seront", "seraient"];
const FR_MID_ADVERBS: [&str; 12] = ["très", "trop", "si", "assez", "bien", "plus", "moins", "vraiment", "pas", "toujours", "déjà", "encore"];
const FR_CLITICS: [&str; 11] = ["ne", "me", "te", "se", "le", "la", "les", "lui", "leur", "y", "en"];
/// (singular, plural) third persons no ending rule links.
const FR_VERB_PAIRS: [(&str, &str); 6] = [("est", "sont"), ("a", "ont"), ("va", "vont"), ("fait", "font"), ("peut", "peuvent"), ("veut", "veulent")];

/// The part after an elision: n'est -> est (the word itself when there is none).
fn tail(folded: &str) -> &str {
    folded.rsplit('\'').next().unwrap_or(folded)
}

fn pick(rng: &mut Rng, options: Vec<String>) -> Option<String> {
    if options.is_empty() { None } else { Some(options[rng.below(options.len())].clone()) }
}

/// Every grammar error this sentence can carry (at most one per word and type).
pub fn grammar_sites(sentence: &str, lang: Lang, families: &Families, lex: &GrammarLex, rng: &mut Rng) -> Vec<Site> {
    let words = split(sentence);
    let folded: Vec<String> = words.iter().map(|w| fold(w.core(sentence))).collect();
    // the word `back` places before `i`, when no punctuation stands between them
    let before = |i: usize, back: usize| -> &str { if i >= back && (i - back..i).all(|k| !words[k].has_trailing_punct()) { folded[i - back].as_str() } else { "" } };
    let past_marker = folded.iter().enumerate().any(|(k, w)| w == "yesterday" || w == "ago" || (w == "last" && folded.get(k + 1).is_some_and(|n| EN_PAST_AFTER_LAST.contains(&n.as_str()))));
    // the plain past forms of the sentence (was, went, said…): another one makes a past story
    let is_past = |w: &str| matches!(w, "was" | "were" | "did" | "had" | "didn't" | "wasn't" | "weren't" | "couldn't") || families.irregular(w).any(|v| v[1] == w && v[0] != w && v[2] != w);
    let pasts: Vec<usize> = if lang == Lang::En { (0..words.len()).filter(|&k| is_past(&folded[k])).collect() } else { Vec::new() };
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let core = w.core(sentence);
        // lowercase words only: a capital is a name or a sentence start
        if core.is_empty() || shape(core) != Shape::Lower || i == 0 {
            continue;
        }
        let f = folded[i].as_str();
        let prev = before(i, 1);
        if prev.is_empty() {
            continue;
        }
        let mut add = |kind: ErrorType, typed: Option<String>| {
            if let Some(typed) = typed.filter(|t| t != f) {
                out.push(Site { word: i, kind, typed });
            }
        };
        match lang {
            Lang::En => {
                if !f.chars().all(|c| c.is_ascii_lowercase() || c == '\'') {
                    continue;
                }
                let en = |form: &str| (lex.en)(form).is_some_and(|x| x >= 1.0);
                let members = families.english(f, lex.en, 1.0);
                let number: Vec<&str> = members.iter().filter(|m| m.kind == Kind::Number).map(|m| m.to.as_str()).collect();
                // the base this -s form comes from / the -s form of this base
                let bare = number.iter().find(|m| f.len() > m.len() && f.ends_with('s') && !m.ends_with('s')).copied();
                let with_s = number.iter().find(|m| m.len() > f.len() && m.ends_with('s') && !f.ends_with('s')).copied();
                let is_verb = |base: &str| EN_VERBS.contains(&base) || families.irregular(base).any(|v| v[0] == base);
                let after_subject = EN_SUBJECTS.contains(&prev);

                // subject-verb agreement, the subject not a pronoun right before
                if !after_subject && !EN_AUX.contains(&prev) && prev != "there" && prev != "here" {
                    let partner = match f {
                        "is" => Some("are"),
                        "are" => Some("is"),
                        "was" => Some("were"),
                        "were" => Some("was"),
                        "has" => Some("have"),
                        "does" => Some("do"),
                        "doesn't" => Some("don't"),
                        "don't" => Some("doesn't"),
                        _ => None,
                    };
                    if let Some(p) = partner {
                        add(ErrorType::EnSva, Some(p.to_string()));
                    } else if !EN_DET.contains(&prev) {
                        if let Some(b) = bare.filter(|b| is_verb(b)) {
                            // "Tom likes" / "the dog barks": the subject is singular
                            if !prev.ends_with('s') {
                                add(ErrorType::EnSva, Some(b.to_string()));
                            }
                        } else if let Some(s) = with_s.filter(|_| is_verb(f)) {
                            // "the dogs bark": only after a plural noun
                            let plural = matches!(prev, "people" | "children" | "men" | "women") || (prev.ends_with('s') && !prev.ends_with("ss") && en(&prev[..prev.len() - 1]) && prev.len() > 3);
                            if plural {
                                add(ErrorType::EnSva, Some(s.to_string()));
                            }
                        }
                    }
                }
                // noun number after a determiner or a number
                if EN_PLURAL_DET.contains(&prev) {
                    add(ErrorType::EnNumber, bare.or(irregular_noun(f, false)).map(|s| s.to_string()));
                } else if EN_SINGULAR_DET.contains(&prev) {
                    let closes = w.has_trailing_punct() || i + 1 == words.len() || folded.get(i + 1).is_some_and(|n| EN_AFTER_NOUN.contains(&n.as_str()));
                    if closes && (lex.en)(f).is_some() {
                        let plural = with_s.filter(|p| (lex.en)(p).is_some_and(|x| x >= 2.0)).or(irregular_noun(f, true));
                        add(ErrorType::EnNumber, plural.map(|s| s.to_string()));
                    }
                }
                // the regular or irregular base of a past form / participle / -ing form
                let regular_base = members.iter().map(|m| m.to.as_str()).find(|m| ed_forms(m).iter().any(|e| e == f));
                let irregular: Vec<&[String; 3]> = families.irregular(f).collect();
                let left = if EN_MID_ADVERBS.contains(&prev) { before(i, 2) } else { prev };
                // tense: a past form in a sentence with a past marker, typed in the present
                let past_story = pasts.iter().any(|&k| k != i);
                if (past_marker || past_story) && !matches!(left, "got" | "get" | "gets" | "getting") && !EN_HAVE.contains(&left) && !EN_BE.contains(&left) && !EN_DET.contains(&prev) && !EN_AUX.contains(&prev) {
                    let present = match f {
                        "was" if prev == "i" => Some("am".to_string()),
                        "was" => Some("is".to_string()),
                        "were" => Some("are".to_string()),
                        _ => irregular.iter().find(|v| v[1] == f && v[0] != f).map(|v| v[0].clone()).or(regular_base.filter(|b| en(b)).map(|b| b.to_string())),
                    };
                    add(if past_marker { ErrorType::EnTense } else { ErrorType::EnTenseSeq }, present);
                }
                // have + participle, be + -ing, be + irregular participle
                if EN_HAVE.contains(&left) {
                    let mut wrong: Vec<String> = Vec::new();
                    for v in irregular.iter().filter(|v| v[2] == f) {
                        wrong.extend([v[0].clone(), v[1].clone()].into_iter().filter(|x| x != f));
                    }
                    if wrong.is_empty() {
                        wrong.extend(regular_base.filter(|b| en(b)).map(|b| b.to_string()));
                    }
                    add(ErrorType::EnParticiple, pick(rng, wrong));
                } else if EN_BE.contains(&left) {
                    let ing_base = members.iter().map(|m| m.to.as_str()).find(|m| ing_forms(m).iter().any(|e| e == f) && en(m));
                    let mut wrong: Vec<String> = ing_base.into_iter().map(|b| b.to_string()).collect();
                    for v in irregular.iter().filter(|v| v[2] == f && v[1] != f) {
                        wrong.extend([v[0].clone(), v[1].clone()]);
                    }
                    add(ErrorType::EnParticiple, pick(rng, wrong));
                }
            }
            Lang::Fr => {
                let (head, t) = f.split_at(f.len() - tail(f).len());
                if t.is_empty() || !t.chars().all(|c| c.is_alphabetic()) {
                    continue;
                }
                let fr = |form: &str| (lex.fr)(form).is_some_and(|x| x >= 0.5);
                if !fr(t) {
                    continue;
                }
                let typed = |form: String| Some(format!("{head}{form}"));
                // noun number after a determiner
                if head.is_empty() && FR_PLURAL_DET.contains(&prev) {
                    let singular = [("eaux", "eau"), ("aux", "al"), ("s", ""), ("x", "")].iter().find_map(|(end, to)| t.strip_suffix(end).map(|stem| format!("{stem}{to}")).filter(|s| s.chars().count() >= 3 && fr(s)));
                    add(ErrorType::FrNumber, singular);
                } else if head.is_empty() && FR_SINGULAR_DET.contains(&prev) && !t.ends_with(['s', 'x', 'z']) && fr(&format!("{t}s")) && t.chars().count() >= 3 {
                    add(ErrorType::FrNumber, Some(format!("{t}s")));
                }
                // the four forms of an adjective or participle: base, base + e, + s, + es
                let base = ["es", "e", "s", ""].iter().find_map(|end| t.strip_suffix(end).filter(|b| b.chars().count() >= 3 && !b.ends_with('e') && fr(b) && fr(&format!("{b}e")) && fr(&format!("{b}s")) && fr(&format!("{b}es"))));
                if let Some(b) = base.filter(|_| head.is_empty()) {
                    let kind = if b.ends_with('é') { ErrorType::FrEtre } else { ErrorType::FrAdjective };
                    let left_at = if FR_MID_ADVERBS.contains(&prev) { 2 } else { 1 };
                    let left = tail(before(i, left_at));
                    let subject = before(i, left_at + 1);
                    let (feminine, plural) = (t.strip_suffix('s').unwrap_or(t).ends_with('e') && t.strip_suffix('s').unwrap_or(t) != b, t.ends_with('s'));
                    let form = |fem: bool, pl: bool| format!("{b}{}{}", if fem { "e" } else { "" }, if pl { "s" } else { "" });
                    let mut wrong: Vec<String> = Vec::new();
                    if (FR_ETRE_SINGULAR.contains(&left) && !plural) || (FR_ETRE_PLURAL.contains(&left) && plural) {
                        wrong.push(form(feminine, !plural));
                        if (matches!(subject, "il" | "ils") && !feminine) || (matches!(subject, "elle" | "elles") && feminine) {
                            wrong.push(form(!feminine, plural));
                        }
                    } else if kind == ErrorType::FrAdjective && !plural && ((FR_FEMININE_DET.contains(&prev) && feminine) || (FR_MASCULINE_DET.contains(&prev) && !feminine && !w.has_trailing_punct() && i + 1 < words.len())) {
                        wrong.push(form(!feminine, false));
                    }
                    add(kind, pick(rng, wrong).and_then(typed));
                }
                // verb person after a subject pronoun (a clitic may stand between)
                let subject = if head == "j'" {
                    "je"
                } else if !head.is_empty() || FR_CLITICS.contains(&prev) {
                    before(i, if head.is_empty() { 2 } else { 1 })
                } else {
                    prev
                };
                let person = match subject {
                    "je" => 1,
                    "tu" => 2,
                    "il" | "elle" | "on" => 3,
                    "ils" | "elles" => 6,
                    "vous" if head.is_empty() && prev == "vous" => 5,
                    _ => 0,
                };
                if person != 0 {
                    let mut wrong: Vec<String> = Vec::new();
                    let swap = |ends: &[&str], right: &str, wrong: &mut Vec<String>| {
                        if let Some(stem) = t.strip_suffix(right).filter(|s| s.chars().count() >= 2) {
                            wrong.extend(ends.iter().filter(|e| **e != right).map(|e| format!("{stem}{e}")).filter(|x| fr(x)));
                        }
                    };
                    let er_verb = |end: &str| t.strip_suffix(end).is_some_and(|stem| (lex.fr)(&format!("{stem}er")).is_some());
                    match person {
                        1 | 3 if er_verb("e") => swap(&["e", "es", "ent"], "e", &mut wrong),
                        2 if er_verb("es") => swap(&["e", "es", "ent"], "es", &mut wrong),
                        6 if er_verb("ent") => swap(&["e", "es", "ent"], "ent", &mut wrong),
                        5 if er_verb("ez") => swap(&["ez", "er", "é"], "ez", &mut wrong),
                        _ => {}
                    }
                    if wrong.is_empty() {
                        match person {
                            1 | 2 => {
                                swap(&["ais", "ait", "aient"], "ais", &mut wrong);
                                if wrong.is_empty() {
                                    swap(&["s", "t"], "s", &mut wrong);
                                    swap(&["x", "t"], "x", &mut wrong);
                                }
                            }
                            3 => {
                                swap(&["ais", "ait", "aient"], "ait", &mut wrong);
                                // (finit / finis, fait / fais; never est: "es" + s)
                                if wrong.is_empty() && !t.ends_with("ent") && !t.ends_with("st") {
                                    swap(&["s", "t"], "t", &mut wrong);
                                }
                                wrong.extend(FR_VERB_PAIRS.iter().filter(|(s, _)| *s == t).map(|(_, p)| p.to_string()));
                            }
                            6 => {
                                swap(&["ais", "ait", "aient"], "aient", &mut wrong);
                                wrong.extend(FR_VERB_PAIRS.iter().filter(|(_, p)| *p == t).map(|(s, _)| s.to_string()));
                            }
                            _ => {}
                        }
                    }
                    add(ErrorType::FrVerb, pick(rng, wrong).and_then(typed));
                }
            }
        }
    }
    out
}

/// The irregular plural (or singular) of a noun: man / men.
fn irregular_noun(word: &str, want_plural: bool) -> Option<&'static str> {
    const NOUNS: [(&str, &str); 8] = [("man", "men"), ("woman", "women"), ("child", "children"), ("person", "people"), ("foot", "feet"), ("tooth", "teeth"), ("mouse", "mice"), ("goose", "geese")];
    NOUNS.iter().find_map(|(s, p)| if want_plural && *s == word { Some(*p) } else if !want_plural && *p == word { Some(*s) } else { None })
}

/// Cut running text into sentences (the tokens up to and including a sentence end).
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let words: Vec<Word> = split(line);
        let mut from = 0;
        for (i, w) in words.iter().enumerate() {
            if w.ends_sentence || i + 1 == words.len() {
                out.push(line[words[from].start..w.end].to_string());
                from = i + 1;
            }
        }
    }
    out
}

/// The sentence with the core of word `i` replaced.
pub fn with_word(sentence: &str, i: usize, core: &str) -> String {
    let w = split(sentence)[i];
    format!("{}{}{}", &sentence[..w.core_start], core, &sentence[w.core_end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rng_is_repeatable() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        let xs: Vec<usize> = (0..20).map(|_| a.below(100)).collect();
        let ys: Vec<usize> = (0..20).map(|_| b.below(100)).collect();
        assert_eq!(xs, ys);
        assert!(xs.iter().any(|x| *x != xs[0]));
        let mut v: Vec<u32> = (0..10).collect();
        a.shuffle(&mut v);
        let mut sorted = v.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..10).collect::<Vec<u32>>());
    }

    #[test]
    fn neighbours_on_the_board() {
        let t = adjacent('t');
        for k in ['r', 'y', 'f', 'g'] {
            assert!(t.contains(&k), "{k}");
        }
        assert!(adjacent('o').contains(&'p') && adjacent('o').contains(&'i') && adjacent('o').contains(&'l'));
        assert!(adjacent('é').is_empty());
        assert!(adjacent('a').contains(&'q') && adjacent('a').contains(&'s') && adjacent('a').contains(&'z'));
    }

    #[test]
    fn slips_are_one_edit_and_keep_the_first_letter() {
        let mut rng = Rng::new(3);
        for _ in 0..200 {
            let s = slip("keyboard", &mut rng).unwrap();
            assert_ne!(s, "keyboard");
            assert!(s.starts_with('k'));
            assert!((s.len() as i32 - 8).abs() <= 1);
        }
        assert_eq!(slip("to", &mut rng), None);
    }

    #[test]
    fn an_extra_key_adds_one_neighbour() {
        let mut rng = Rng::new(5);
        for _ in 0..100 {
            let s = extra_key("to", &mut rng).unwrap();
            assert_eq!(s.len(), 3);
            assert!(s.starts_with('t'));
        }
    }

    fn lex_for_tests() -> (impl Fn(&str) -> bool, impl Fn(&str) -> bool, impl Fn(&str) -> bool) {
        let known = |w: &str| matches!(w, "their" | "house" | "it" | "starts" | "start" | "to" | "work" | "they" | "don't" | "like" | "likes" | "the" | "is" | "big");
        let english = |w: &str| matches!(w, "starts" | "start" | "work" | "works" | "like" | "likes");
        let french = |w: &str| matches!(w, "mangé" | "manger" | "a" | "il");
        (known, english, french)
    }

    #[test]
    fn english_sites() {
        let (known, english, french) = lex_for_tests();
        let lex = Lexicon { known: &known, english: &english, french: &french };
        let table = Confusions::shipped();
        let mut rng = Rng::new(1);
        let s = "Their house is big. It starts to work, they don't like Tom.";
        let got = sites(s, Lang::En, &table, &lex, &mut rng);
        let has = |word: usize, kind: ErrorType, typed: &str| got.iter().any(|x| x.word == word && x.kind == kind && x.typed == typed);
        assert!(got.iter().any(|x| x.word == 0 && x.kind == ErrorType::Confusion && (x.typed == "There" || x.typed == "They're")));
        assert!(has(5, ErrorType::Agreement, "start"));
        assert!(has(9, ErrorType::Apostrophe, "dont"));
        assert!(got.iter().any(|x| x.word == 6 && x.kind == ErrorType::Confusion));
        assert!(got.iter().any(|x| x.word == 1 && x.kind == ErrorType::SlipLong));
        // the name is never a test word, and "like" after "don't" is not after a subject
        assert!(!got.iter().any(|x| x.word == 11));
        assert!(!got.iter().any(|x| x.word == 10 && x.kind == ErrorType::Agreement));
        // every slip is a non-word
        assert!(got.iter().filter(|x| matches!(x.kind, ErrorType::SlipLong | ErrorType::SlipShort | ErrorType::ExtraKey)).all(|x| !known(&x.typed)));
    }

    #[test]
    fn the_bare_form_after_they_takes_an_s() {
        let (known, english, french) = lex_for_tests();
        let lex = Lexicon { known: &known, english: &english, french: &french };
        let table = Confusions::shipped();
        let got = sites("So they like it.", Lang::En, &table, &lex, &mut Rng::new(2));
        assert!(got.iter().any(|x| x.word == 2 && x.kind == ErrorType::Agreement && x.typed == "likes"));
    }

    #[test]
    fn french_sites() {
        let (known, english, french) = lex_for_tests();
        let lex = Lexicon { known: &known, english: &english, french: &french };
        let table = Confusions::shipped();
        let got = sites("Il a mangé.", Lang::Fr, &table, &lex, &mut Rng::new(1));
        assert!(got.iter().any(|x| x.word == 1 && x.kind == ErrorType::FrHomophone && x.typed == "à"));
        assert!(got.iter().any(|x| x.word == 2 && x.kind == ErrorType::FrParticiple && x.typed == "manger"));
    }

    fn grammar(sentence: &str, lang: Lang) -> Vec<(usize, ErrorType, String)> {
        const EN: &[&str] = &["dog", "dogs", "day", "days", "meeting", "meetings", "is", "are", "was", "were", "like", "likes", "liked", "liking", "go", "goes", "went", "gone", "going", "finish", "finished", "finishes", "see", "saw", "seen", "sees", "eat", "eats", "ate", "eaten", "eating", "people", "town"];
        const FR: &[&str] = &["enfant", "enfants", "petit", "petite", "petits", "petites", "mange", "manges", "mangent", "manger", "allé", "allée", "allés", "allées", "est", "sont", "veux", "veut", "maison", "maisons", "clé", "clés"];
        let en = |w: &str| EN.contains(&w).then_some(20.0);
        let fr = |w: &str| FR.contains(&w).then_some(20.0);
        let lex = GrammarLex { en: &en, fr: &fr };
        grammar_sites(sentence, lang, &Families::shipped(), &lex, &mut Rng::new(4)).into_iter().map(|s| (s.word, s.kind, s.typed)).collect()
    }

    #[test]
    fn english_grammar_sites() {
        let got = grammar("The people in this town are nice, Tom likes the three dogs.", Lang::En);
        assert!(got.contains(&(5, ErrorType::EnSva, "is".to_string())), "{got:?}");
        assert!(got.contains(&(8, ErrorType::EnSva, "like".to_string())), "{got:?}");
        assert!(got.contains(&(11, ErrorType::EnNumber, "dog".to_string())), "{got:?}");
        // right after a subject pronoun it is M3's agreement type, not this one
        assert!(!grammar("So they are nice.", Lang::En).iter().any(|s| s.1 == ErrorType::EnSva));
        let got = grammar("We have a meeting, she has finished and yesterday he went home.", Lang::En);
        assert!(got.contains(&(3, ErrorType::EnNumber, "meetings".to_string())), "{got:?}");
        assert!(got.contains(&(6, ErrorType::EnParticiple, "finish".to_string())), "{got:?}");
        assert!(got.contains(&(10, ErrorType::EnTense, "go".to_string())), "{got:?}");
        let got = grammar("He was eating when she saw him.", Lang::En);
        assert!(got.contains(&(2, ErrorType::EnParticiple, "eat".to_string())), "{got:?}");
        assert!(got.contains(&(5, ErrorType::EnTenseSeq, "see".to_string())), "{got:?}");
    }

    #[test]
    fn french_grammar_sites() {
        let got = grammar("Les enfants sont petits, ils mangent une petite maison.", Lang::Fr);
        assert!(got.contains(&(1, ErrorType::FrNumber, "enfant".to_string())), "{got:?}");
        assert!(got.contains(&(3, ErrorType::FrAdjective, "petit".to_string())), "{got:?}");
        assert!(got.iter().any(|s| s.0 == 5 && s.1 == ErrorType::FrVerb && (s.2 == "mange" || s.2 == "manges")), "{got:?}");
        assert!(got.contains(&(7, ErrorType::FrAdjective, "petit".to_string())), "{got:?}");
        let got = grammar("Hier elle est allée là et je veux une clé.", Lang::Fr);
        assert!(got.iter().any(|s| s.0 == 3 && s.1 == ErrorType::FrEtre && (s.2 == "allées" || s.2 == "allé")), "{got:?}");
        assert!(got.contains(&(7, ErrorType::FrVerb, "veut".to_string())), "{got:?}");
        assert!(got.contains(&(9, ErrorType::FrNumber, "clés".to_string())), "{got:?}");
    }

    #[test]
    fn sentences_and_replacement() {
        let s = sentences("One two. Three four! Five\n# note\nSix seven.");
        assert_eq!(s, ["One two.", "Three four!", "Five", "Six seven."]);
        assert_eq!(with_word("It starts, (now).", 1, "start"), "It start, (now).");
    }
}
