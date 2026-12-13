//! What the text before the word tells us: is this a sentence start, what was the previous word
//! (for the bigram and the title/determiner rules), are we inside code or a quote, and the
//! running language estimate P(fr) from the last eight words (02 §5.1). Only the last ~300
//! characters are read, whatever the field holds, so the cost is bounded.
//! Pure parts (tested): sentence starts and abbreviations, quotes and code, the estimate.
//! Doc: docs/ENGINE.md §2.

use std::collections::HashSet;

use smallvec::SmallVec;

use crate::lexicon::{LANG_EN, LANG_FR, Lexicon};
use crate::lm::{NUM, SENT_START};
use crate::params::Params;
use crate::token::{Chars, lower};

/// Abbreviations after which a period does not end a sentence (02 §6.1). Lowercase, no final dot.
pub const ABBREVIATIONS: &[&str] = &[
    "e.g", "i.e", "etc", "vs", "mr", "mrs", "ms", "dr", "st", "no", "cf", "p", "pp", "env", "m", "mme", "mlle", "ex", "c.-à-d", "fig", "approx", "dept", "inc", "ltd", "jr", "sr", "prof", "pr", "vol", "ch", "chap", "ed", "al", "éd", "av", "bd", "tél", "sté", "max", "min", "nb", "ps",
];

/// Titles and honorifics: an unknown word after one is a name (02 §4.1).
pub const TITLES: &[&str] = &["mr", "mrs", "ms", "miss", "dr", "m", "mme", "mlle", "lord", "lady", "saint", "st", "sir", "dame", "pr", "prof", "king", "queen", "prince", "princess", "captain", "général", "roi", "reine", "guild", "clan"];

/// Determiners that usually precede a common noun (protection: −).
pub const DETERMINERS: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "my", "your", "his", "her", "its", "our", "their", "some", "any", "no", "every", "each", "le", "la", "les", "l", "un", "une", "des", "de", "du", "d", "ce", "cet", "cette", "ces", "mon", "ma", "mes", "ton", "ta", "tes", "son", "sa", "ses", "notre", "nos", "votre", "vos", "leur", "leurs", "quelque", "quelques", "chaque", "au", "aux",
];

/// Prepositions before a capitalised word that make it a place name (protection: +).
pub const PLACE_PREPOSITIONS: &[&str] = &["in", "at", "from", "to", "near", "à", "a", "chez", "vers", "en", "dans", "de", "depuis"];

/// Lowercase conjunctions that continue a previous unfinished chat line.
const CONTINUATIONS: &[&str] = &["and", "but", "or", "so", "et", "mais", "ou", "donc", "car", "puis"];

/// The analysis of `before`.
#[derive(Clone, Debug, Default)]
pub struct Before {
    /// The word is the first of a sentence (field start, or after . ! ? … or a newline).
    pub sentence_start: bool,
    /// The sentence start came from a newline, not punctuation.
    pub after_newline: bool,
    /// The previous character (skipping spaces) was a colon.
    pub after_colon: bool,
    /// Inside backticks, a code-indented line, or right after an opening quote.
    pub in_code: bool,
    pub in_quote: bool,
    /// The previous token, lowercased, without punctuation (empty if none).
    pub prev1: Chars,
    /// Lexicon id of prev1, `SENT_START` at a sentence start, `None` if unknown.
    pub prev1_id: Option<u32>,
    /// Lexicon id of the word typed after this one (read-ahead), `None` if unknown or none.
    pub next1_id: Option<u32>,
    pub prev_is_title: bool,
    pub prev_is_determiner: bool,
    pub prev_is_place_prep: bool,
    /// The previous line ended without punctuation (chat continuation heuristic).
    pub prev_line_open: bool,
    /// Running estimate of P(French) from the last words.
    pub p_fr: f32,
    /// The field is empty before the word.
    pub field_start: bool,
}

fn is_sentence_end(ch: char) -> bool {
    matches!(ch, '.' | '!' | '?' | '…' | '。')
}

fn is_closer(ch: char) -> bool {
    matches!(ch, '"' | '\'' | ')' | ']' | '}' | '»' | '”' | '’' | '*' | '_')
}

fn is_opening_quote(ch: char) -> bool {
    matches!(ch, '"' | '`' | '«' | '“' | '‘')
}

/// Strip leading/trailing punctuation from a token, leaving letters, digits and inner marks.
fn core(tok: &str) -> &str {
    tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
}

fn looks_like_code_or_url(tok: &str) -> bool {
    tok.contains("://")
        || tok.contains("www.")
        || tok.contains('/')
        || tok.contains('\\')
        || tok.contains('@')
        || tok.contains("()")
        || tok.ends_with(".rs")
        || tok.ends_with(".exe")
        || tok.ends_with(".com")
        || tok.ends_with(".org")
        || tok.ends_with(".net")
        || tok.ends_with(".md")
        || tok.ends_with(".txt")
        || tok.ends_with(".py")
}

/// Does `tok` (ending with '.') name an abbreviation that does not end a sentence?
fn is_abbreviation(tok: &str, abbreviations: &HashSet<String>) -> bool {
    let t = tok.trim_end_matches(|c: char| is_closer(c));
    let Some(stem) = t.strip_suffix('.') else { return false };
    if stem.is_empty() {
        return false;
    }
    if stem.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    if stem.chars().count() == 1 && stem.chars().all(|c| c.is_alphabetic()) {
        return true; // (an initial)
    }
    let lc: String = stem.chars().map(lower).collect();
    abbreviations.contains(lc.as_str()) || looks_like_code_or_url(&lc)
}

/// Analyse the text before the word.
/// French elision prefixes (the same list the engine splits words on).
pub const ELISIONS: &[&str] = &["l", "d", "qu", "j", "n", "s", "c", "m", "t", "ç", "jusqu", "lorsqu", "puisqu", "quoiqu"];

/// The word after a French elision, for a lowercase token missing from the lexicon:
/// "c'est" -> "est", "l'école" -> "école". `None` for "don't", "it's" (not an elision prefix).
pub fn elided_tail(lower: &str) -> Option<&str> {
    let pos = lower.find(['\u{27}', '’'])?;
    let apos_len = lower[pos..].chars().next().map_or(1, |c| c.len_utf8());
    let (head, tail) = (&lower[..pos], &lower[pos + apos_len..]);
    (!tail.is_empty() && ELISIONS.contains(&head)).then_some(tail)
}

pub fn analyse(before: &str, lex: &Lexicon, p: &Params, prior_p_fr: f32, abbreviations: &HashSet<String>) -> Before {
    let mut out = Before { p_fr: prior_p_fr, ..Default::default() };
    // only the tail, on a char boundary
    let mut start = before.len().saturating_sub(300);
    while start < before.len() && !before.is_char_boundary(start) {
        start += 1;
    }
    let tail = &before[start..];
    // the current line (after the last newline): code indentation counts even on an empty line
    let current_line = match tail.rfind('\n') {
        Some(i) => &tail[i + 1..],
        None => tail,
    };
    if current_line.starts_with("    ") || current_line.starts_with('\t') {
        out.in_code = true;
    }
    if tail.trim().is_empty() {
        out.sentence_start = true;
        out.field_start = true;
        out.prev1_id = Some(SENT_START);
        return out;
    }

    // trailing whitespace and the character before it
    let trimmed = tail.trim_end_matches([' ', '\t']);
    let newline_right_before = trimmed.ends_with('\n') || trimmed.ends_with('\r');
    let trimmed_all = tail.trim_end();
    let last_char = trimmed_all.chars().next_back().unwrap_or(' ');
    let directly_attached = tail.len() == trimmed_all.len(); // no whitespace between before and the word

    // the current line (after the last newline) for code and quote checks
    let line = match trimmed_all.rfind('\n') {
        Some(i) => &trimmed_all[i + 1..],
        None => trimmed_all,
    };
    if line.matches('`').count() % 2 == 1 {
        out.in_code = true;
    }
    if directly_attached {
        if is_opening_quote(last_char) {
            out.in_quote = true;
        }
        if last_char == '\'' {
            // (an apostrophe after a space opens a quote; after a letter it is an elision: l'école)
            let before_quote = trimmed_all[..trimmed_all.len() - 1].chars().next_back();
            if before_quote.is_none_or(|c| c.is_whitespace()) {
                out.in_quote = true;
            }
        }
    }

    // tokens of the tail (ring buffer of last 16 tokens, zero shift)
    let mut ring = [""; 16];
    let mut ring_len = 0usize;
    let mut ring_head = 0usize;
    for t in tail.split_whitespace() {
        ring[ring_head] = t;
        ring_head = (ring_head + 1) & 15;
        ring_len = (ring_len + 1).min(16);
    }
    let mut toks: SmallVec<[&str; 16]> = SmallVec::new();
    let start_idx = if ring_len == 16 { ring_head } else { 0 };
    for k in 0..ring_len {
        toks.push(ring[(start_idx + k) & 15]);
    }
    let last_tok = toks.last().copied().unwrap_or("");

    // sentence start
    if newline_right_before {
        out.sentence_start = true;
        out.after_newline = true;
        // the previous line's end
        let prev_line = trimmed.trim_end_matches(['\n', '\r']).trim_end();
        let prev_end = prev_line.chars().next_back();
        out.prev_line_open = prev_end.is_some_and(|c| c.is_alphanumeric());
    } else if !directly_attached {
        let stripped = last_tok.trim_end_matches(is_closer);
        let end = stripped.chars().next_back().unwrap_or(' ');
        if is_sentence_end(end) && !is_abbreviation(last_tok, abbreviations) {
            out.sentence_start = true;
        }
        if end == ':' {
            out.after_colon = true;
        }
    } else if last_char == '(' || last_char == '[' || last_char == '-' || last_char == '—' {
        // (a word glued to an opening bracket or a dash: no sentence start, no context)
    }

    // previous token (stack buffers, zero heap allocations)
    if !directly_attached || last_char == '\'' || last_char == '’' {
        let with_apos = core(last_tok);
        let c = with_apos.trim_end_matches(['\'', '’']);
        let mut lc_arr = ['\0'; crate::token::MAX_WORD];
        let mut lc_len = 0usize;
        let mut lcs_buf = [0u8; crate::token::MAX_WORD * 4];
        let mut lcs_len = 0usize;
        for ch in c.chars() {
            let lch = lower(ch);
            if lc_len < lc_arr.len() {
                lc_arr[lc_len] = lch;
                lc_len += 1;
            }
            if lcs_len + lch.len_utf8() <= lcs_buf.len() {
                lcs_len += lch.encode_utf8(&mut lcs_buf[lcs_len..]).len();
            }
        }
        out.prev1 = Chars::from_slice(&lc_arr[..lc_len]);
        if !c.is_empty() {
            let lcs = std::str::from_utf8(&lcs_buf[..lcs_len]).unwrap_or("");
            out.prev_is_title = TITLES.contains(&lcs);
            out.prev_is_determiner = DETERMINERS.contains(&lcs);
            out.prev_is_place_prep = PLACE_PREPOSITIONS.contains(&lcs);
            if !out.sentence_start {
                if c.chars().all(|ch| ch.is_ascii_digit() || ch == '.' || ch == ',') {
                    out.prev1_id = Some(NUM);
                } else {
                    // (an elision keeps its apostrophe in the lexicon: l', d', qu')
                    let mut apos_buf = [0u8; crate::token::MAX_WORD * 4 + 4];
                    let mut apos_len = 0usize;
                    for ch in with_apos.chars() {
                        let lch = if ch == '’' { '\'' } else { lower(ch) };
                        if apos_len + lch.len_utf8() <= apos_buf.len() {
                            apos_len += lch.encode_utf8(&mut apos_buf[apos_len..]).len();
                        }
                    }
                    let apos = std::str::from_utf8(&apos_buf[..apos_len]).unwrap_or("");
                    out.prev1_id = lex.lookup_str(apos).or_else(|| lex.lookup_str(lcs)).or_else(|| elided_tail(lcs).and_then(|t| lex.lookup_str(t)));
                }
            }
        }
    }
    if out.sentence_start {
        out.prev1_id = Some(SENT_START);
    }

    // running language estimate over the last eight tokens (an elision counts as two: c'est = c' + est)
    let n = toks.len();
    let mut buf = String::with_capacity(24);
    let mut pieces: SmallVec<[&str; 20]> = SmallVec::new();
    for t in toks[n.saturating_sub(8)..].iter() {
        let c = core(t);
        if let Some(pos) = c.find(['\'', '’'])
            && pos > 0
            && pos < c.len() - 1
            && pos <= 9
        {
            let head_lc: String = c[..pos].chars().map(lower).collect();
            if ELISIONS.contains(&head_lc.as_str()) {
                let apos_len = c[pos..].chars().next().map_or(1, |ch| ch.len_utf8());
                pieces.push(&c[..pos + apos_len]);
                pieces.push(&c[pos + apos_len..]);
            } else {
                pieces.push(c);
            }
        } else {
            pieces.push(c);
        }
    }
    for piece in pieces {
        if piece.is_empty() {
            continue;
        }
        buf.clear();
        for ch in piece.chars() {
            buf.push(if ch == '’' { '\'' } else { lower(ch) });
        }
        let found = lex.lookup_str(&buf).or_else(|| lex.lookup_str(buf.trim_end_matches('\'')));
        if let Some(id) = found {
            let lang = lex.lang(id);
            if lang == LANG_EN {
                out.p_fr *= p.lang_alpha;
            } else if lang == LANG_FR {
                out.p_fr = p.lang_alpha * out.p_fr + (1.0 - p.lang_alpha);
            } else if lang == (LANG_EN | LANG_FR) {
                let fe = lex.fpm_en(id);
                let ff = lex.fpm_fr(id);
                let lr = ((ff + 0.05) / (fe + 0.05)).ln();
                if lr.abs() >= 3.5 {
                    let t = 1.0 / (1.0 + (-lr).exp());
                    let step = 0.5 * (1.0 - p.lang_alpha);
                    out.p_fr = (1.0 - step) * out.p_fr + step * t;
                }
            }
        }
    }
    out
}

/// The shipped abbreviation set as an owned set (the engine adds the user's own).
pub fn default_abbreviations() -> HashSet<String> {
    ABBREVIATIONS.iter().map(|s| s.to_string()).collect()
}

/// The chat continuation heuristic: a newline after an unfinished line, then a lowercase conjunction.
pub fn is_continuation(before: &Before, typed_lower: &str) -> bool {
    before.after_newline && before.prev_line_open && CONTINUATIONS.contains(&typed_lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_elided_word_counts_as_its_second_part() {
        assert_eq!(elided_tail("c'est"), Some("est"));
        assert_eq!(elided_tail("l’école"), Some("école"));
        assert_eq!(elided_tail("qu'il"), Some("il"));
        assert_eq!(elided_tail("don't"), None);
        assert_eq!(elided_tail("it's"), None);
        assert_eq!(elided_tail("l'"), None);
    }
    use crate::data::Bytes;
    use crate::lexicon::{LexiconBuilder, Row};

    fn lex() -> Lexicon {
        let mut b = LexiconBuilder::default();
        for (w, l) in [("the", LANG_EN), ("went", LANG_EN), ("to", LANG_EN), ("je", LANG_FR), ("vais", LANG_FR), ("chat", LANG_EN | LANG_FR), ("dr", LANG_EN), ("in", LANG_EN), ("c'", LANG_FR), ("est", LANG_FR)] {
            b.add(&Row { form: w, lang: l, fpm: 100.0, flags: 0 });
        }
        let (f, s) = b.finish().unwrap();
        Lexicon::open(Bytes::Owned(f), Bytes::Owned(s)).unwrap()
    }

    fn an(before: &str) -> Before {
        analyse(before, &lex(), &Params::default(), 0.3, &default_abbreviations())
    }

    #[test]
    fn sentence_starts_after_punctuation_newlines_and_at_field_start() {
        assert!(an("").sentence_start);
        assert!(an("").field_start);
        assert!(an("I went. ").sentence_start);
        assert!(an("Really?! ").sentence_start);
        assert!(an("He said \"no.\" ").sentence_start);
        assert!(an("first line\n").sentence_start);
        assert!(an("first line\n").after_newline);
        assert!(!an("I went to ").sentence_start);
        assert!(!an("note: ").sentence_start);
        assert!(an("note: ").after_colon);
    }

    #[test]
    fn abbreviations_urls_and_numbers_do_not_end_a_sentence() {
        assert!(!an("e.g. ").sentence_start);
        assert!(!an("Dr. ").sentence_start);
        assert!(!an("see p. ").sentence_start);
        assert!(!an("J. ").sentence_start);
        assert!(!an("version 3.14. ").sentence_start);
        assert!(!an("in foo.rs. ").sentence_start);
        assert!(!an("at example.com. ").sentence_start);
        assert!(an("I saw them. ").sentence_start);
    }

    #[test]
    fn quotes_code_and_elisions() {
        assert!(an("he said \"").in_quote);
        assert!(an("he said '").in_quote);
        assert!(!an("je vais à l'").in_quote, "an elision is not a quote");
        assert!(an("run `cargo ").in_code);
        assert!(!an("run `cargo` then ").in_code);
        assert!(an("    let x = ").in_code);
        assert!(an("line\n\tfoo ").in_code);
        assert!(!an("plain ").in_code);
    }

    #[test]
    fn the_previous_token_and_its_classes() {
        let b = an("I went to ");
        assert_eq!(b.prev1.to_string_alloc(), "to");
        assert!(b.prev1_id.is_some());
        assert!(b.prev_is_place_prep);
        let b = an("Hello Dr ");
        assert!(b.prev_is_title);
        let b = an("the ");
        assert!(b.prev_is_determiner);
        let b = an("je vais à l'");
        assert_eq!(b.prev1.to_string_alloc(), "l");
        assert!(b.prev_is_determiner);
        let b = an("Done. ");
        assert_eq!(b.prev1_id, Some(SENT_START));
    }

    #[test]
    fn the_language_estimate_follows_the_words() {
        assert!(an("I went to the ").p_fr < 0.1);
        assert!(an("je vais ").p_fr > 0.8);
        let mixed = an("I went to the je vais ");
        assert!(mixed.p_fr > 0.7, "{}", mixed.p_fr);
        let amb = an("chat chat ");
        assert!((amb.p_fr - 0.3).abs() < 1e-6, "ambiguous words leave the prior alone");
        let elided = an("c'est ");
        assert!(elided.p_fr > 0.6, "c'est counts c' and est: {}", elided.p_fr);
    }

    #[test]
    fn chat_continuation() {
        let b = an("I was there\n");
        assert!(b.prev_line_open);
        assert!(is_continuation(&b, "and"));
        assert!(!is_continuation(&b, "then"));
        let b = an("I was there.\n");
        assert!(!is_continuation(&b, "and"));
    }
}
