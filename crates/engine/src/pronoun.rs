//! Contractions typed without their apostrophe whose bare form is also a word or a name: `Ive`
//! (I've, or Jony Ive), `Im`, `Ill` / `ill`, `Id` / `id`, `hell`, `shell`, `wed`, `well`,
//! `lets`. The grammar around the word and the word pairs on both sides decide.
//!
//! A name or a noun is told by what stands before it: a first name or a title (`Jony Ive`,
//! `Mr Ive`), a determiner (`the id`, `an im`, `a shell`) or a preposition that takes an object
//! (`by Ive`, `to hell`), or the same word written as a name earlier in the text. Where none of
//! that holds, the pronoun reading must fit both neighbours far better than the bare word:
//! `that I've` 538 times against `that ive` 0, `I'd love` 432 against `id love` 3, while
//! `ill health` (111) and `feel ill` keep the adjective.

use crate::dataset::DataSet;
use crate::lang::Before;
use crate::lm::SENT_START;
use crate::realword::pair_fit;

/// What the bare form is in its sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// The contraction (I've, she'll).
    Contraction,
    /// The word itself or a name (Jony Ive, ill health, the well).
    Other,
    /// Nothing says.
    Unsure,
}

/// The contraction a bare form stands for, lowercase.
pub fn full_form(lower: &str) -> Option<&'static str> {
    Some(match lower {
        "im" => "i'm",
        "ive" => "i've",
        "ill" => "i'll",
        "id" => "i'd",
        "hell" => "he'll",
        "shell" => "she'll",
        "wed" => "we'd",
        "well" => "we'll",
        "lets" => "let's",
        _ => return None,
    })
}

/// The contraction as written: I'm, I've, I'll, I'd keep the capital of I.
pub fn written(full: &str) -> String {
    match full.strip_prefix('i') {
        Some(rest) if rest.starts_with('\'') => format!("I{rest}"),
        _ => full.to_string(),
    }
}

/// Words after which a noun phrase, never a subject pronoun, comes: the I of `I've` cannot
/// follow them.
const DETERMINERS: &[&str] = &["the", "a", "an", "my", "your", "his", "her", "its", "our", "their", "this", "these", "those", "every", "each", "no", "whose", "mr", "mrs", "ms", "dr", "sir", "saint", "st"];
/// Prepositions that take an object (`by Ive`, `to hell`). Not `like` (`like Ive said`) or
/// `than` (`more than Ive ever seen`).
/// (Not `on`, `in`, `up`: particles too, `come on lets go`.)
const OBJECT_PREPS: &[&str] = &["by", "with", "from", "for", "about", "of", "at", "to", "into", "onto", "without", "between", "against", "among", "towards", "toward", "via", "per", "upon"];
/// Words a new clause, so a subject, follows (`and Ive`, `think Ill`, `sure Id`).
const SUBJECT_SLOT: &[&str] = &[
    "and", "but", "so", "because", "cause", "cuz", "since", "if", "when", "whenever", "while", "though", "although", "that", "what", "where", "why", "how", "who", "until", "unless", "once", "think", "thought", "know",
    "knew", "guess", "hope", "bet", "swear", "promise", "said", "say", "says", "wish", "believe", "sure", "glad", "yes", "yeah", "yep", "ok", "okay", "lol", "oh", "now", "then", "also", "maybe", "probably", "actually",
    "honestly", "tomorrow", "tonight", "today", "later", "as", "than", "or", "like", "sorry", "thanks", "hopefully", "basically", "seriously", "course", "anyway", "anyways", "otherwise", "please",
];

fn core(token: &str) -> &str {
    token.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
}

fn ends_sentence(token: &str) -> bool {
    token.ends_with(['.', '!', '?', ':', ';'])
}

/// A capitalised word that is not capitalised for the sentence: `Jony` in `Jony Ive`. Not `I`,
/// not a word in capitals (`OK`, `LOL`).
fn name_like(tokens: &[&str], i: usize) -> bool {
    let c = core(tokens[i]);
    let mut chars = c.chars();
    let starts_upper = chars.next().is_some_and(|ch| ch.is_uppercase());
    let rest_lower = c.chars().skip(1).any(|ch| ch.is_lowercase());
    starts_upper && rest_lower && c != "I" && i > 0 && !ends_sentence(tokens[i - 1])
}

/// What `typed` (the word as typed, its case kept; `suffix`: the punctuation typed after it) is
/// between `before` (the text before it) and `after` (the text typed after it, when known).
pub fn read(data: &DataSet, before_text: &str, before: &Before, typed: &str, suffix: &str, after: &str) -> Reading {
    let lower = typed.to_lowercase();
    let Some(full) = full_form(&lower) else { return Reading::Unsure };
    let Some(full_id) = data.lexicon.lookup_str(full) else { return Reading::Unsure };
    let tokens: Vec<&str> = before_text.split_whitespace().collect();
    // (the word before, when it is in this sentence and joined to the word by no punctuation)
    let last = tokens.last().copied().filter(|t| !before.sentence_start && before_text.ends_with(char::is_whitespace) && !ends_sentence(t));
    let joined = last.is_some_and(|t| core(t).len() == t.len());
    let prev_lower = last.map(|t| core(t).to_lowercase()).unwrap_or_default();
    let capitalised = typed.chars().next().is_some_and(|c| c.is_uppercase());
    // a name or a noun: a first name or a title before it, a determiner, a preposition
    if joined && (before.prev_is_title || DETERMINERS.contains(&prev_lower.as_str()) || OBJECT_PREPS.contains(&prev_lower.as_str())) {
        return Reading::Other;
    }
    if capitalised && joined && name_like(&tokens, tokens.len() - 1) {
        return Reading::Other;
    }
    // (the same word written as a name earlier in the text: `Jony Ive … and Ive said`)
    if capitalised && (1..tokens.len()).any(|i| core(tokens[i]) == typed && name_like(&tokens, i - 1) && core(tokens[i - 1]).len() == tokens[i - 1].len()) {
        return Reading::Other;
    }
    // the word must go on: `I've.` or `well,` is not this
    if suffix.chars().any(|c| matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | ')')) {
        return Reading::Unsure;
    }
    let Some(next) = after.split_whitespace().next() else { return Reading::Unsure };
    let next_core = core(next);
    if next_core.is_empty() || (next_core.chars().next().is_some_and(|c| c.is_uppercase()) && next_core != "I") {
        return Reading::Unsure;
    }
    let next_lower = next_core.to_lowercase();
    let Some(next_id) = data.lexicon.lookup_str(&next_lower) else { return Reading::Unsure };
    // (`a name said,`: a reporting clause between commas is a name's as often as I've)
    if next.ends_with(',') && matches!(next_lower.as_str(), "said" | "says" | "told" | "added" | "noted" | "explained" | "wrote" | "argued") {
        return Reading::Unsure;
    }
    let prev_id = if before.sentence_start || last.is_none() { Some(SENT_START) } else { data.lexicon.lookup_str(&prev_lower) };
    // (a clause starts here: after a comma, at the sentence start, after `and`, `think`, `sure`)
    let slot = last.is_none() || !joined || SUBJECT_SLOT.contains(&prev_lower.as_str());
    let lm = if before.p_fr < 0.5 { &data.lm_en } else { &data.lm_fr };
    let pairs = lm.bigram_count(full_id, next_id);
    let fit_full = pair_fit(data, before.p_fr, full_id, prev_id, next_id);
    let fit_typed = data.lexicon.lookup_str(&lower).map_or(f32::NEG_INFINITY, |id| pair_fit(data, before.p_fr, id, prev_id, next_id));
    let lead = fit_full - fit_typed;
    // (the capital of I mid-sentence already says I: Ive, Im, Ill, Id)
    let i_capital = capitalised && full.starts_with("i'");
    let need_lead = if i_capital { 1.0 } else if slot { 2.0 } else { 3.5 };
    let need_pairs = if slot || i_capital { 3 } else { 10 };
    // (will takes a plain verb: `ill prepared`, `ill fitting` are the adjective; and `well`
    // before a participle that looks like a plain verb is the adverb: `well put together`)
    if full.ends_with("'ll") && (next_lower.ends_with("ed") || next_lower.ends_with("ing")) && pairs < 20 {
        return Reading::Other;
    }
    if lower == "well" && matches!(next_lower.as_str(), "put" | "set" | "read" | "cut" | "hit" | "let" | "spread" | "shut" | "hurt" | "cost" | "built" | "made" | "done" | "known" | "kept" | "paid" | "thought" | "written") {
        return Reading::Other;
    }
    // (an unknown word before it, mid-clause: too little to go on, `short-term lets`)
    if prev_id.is_none() && !slot {
        return Reading::Unsure;
    }
    if pairs >= need_pairs && lead >= need_lead {
        Reading::Contraction
    } else if lead <= -need_lead {
        Reading::Other
    } else {
        Reading::Unsure
    }
}

