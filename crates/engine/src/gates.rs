//! The hard gates of 02 §4.1: shapes and places where the engine never corrects. Digits and
//! symbols inside, inner dots and apostrophes, internal capitals, ALL-CAPS, two letters or
//! fewer, code and quotes, a title before the word, and the user's own lists. Any gate firing
//! means "leave it", before a single candidate is generated.
//! Pure parts (tested): every gate, with the names from 02 §4.2. Doc: docs/ENGINE.md §2.

use std::collections::HashSet;

use crate::context::{Context, FieldKind};
use crate::lang::Before;
use crate::personal::Personal;
use crate::token::{Casing, casing, hash_chars, is_letter};

/// Which gate fired (for tuning dumps).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Gate {
    Field,
    Short,
    Digit,
    Symbol,
    InnerDot,
    InnerApostrophe,
    InternalCapitals,
    AllCaps,
    Code,
    Quote,
    AfterTitle,
    PersonalWord,
    SessionWord,
    AppWord,
    WindowWord,
    /// Frequent in the n-gram corpus though missing from the dictionaries.
    CorpusWord,
    /// A chat abbreviation or slang word typed lower-case (idk, thx), or letters stretched for
    /// emphasis (sooo, yesss): typed on purpose.
    Chat,
    /// An unknown word written with a capital where no sentence starts: the user wrote a name
    /// (Thorne, Dragun), at every strength level.
    CapitalMidSentence,
    TooLong,
}

/// Field kinds where nothing is ever corrected.
pub fn field_gate(field: FieldKind) -> Option<Gate> {
    match field {
        FieldKind::Code | FieldKind::UrlBar | FieldKind::Password => Some(Gate::Field),
        FieldKind::Text | FieldKind::Chat => None,
    }
}

/// The shape gates on the word itself (no context needed).
pub fn shape_gate(word: &[char]) -> Option<Gate> {
    let n = word.len();
    if n > crate::token::MAX_WORD {
        return Some(Gate::TooLong);
    }
    let letters = word.iter().filter(|c| is_letter(**c)).count();
    for (i, &ch) in word.iter().enumerate() {
        if ch.is_ascii_digit() || ch.is_numeric() {
            return Some(Gate::Digit);
        }
        if matches!(ch, '_' | '@' | '#' | '/' | '\\' | ':' | '+' | '=' | '$' | '%' | '&' | '*' | '<' | '>' | '|' | '~' | '^' | '{' | '}' | '[' | ']') {
            return Some(Gate::Symbol);
        }
        let inner = i > 0 && i + 1 < n;
        if inner && ch == '.' {
            return Some(Gate::InnerDot);
        }
        if inner && (ch == '\'' || ch == '’') {
            return Some(Gate::InnerApostrophe);
        }
    }
    if letters <= 2 {
        return Some(Gate::Short);
    }
    match casing(word) {
        Casing::Mixed => Some(Gate::InternalCapitals),
        Casing::Upper => Some(Gate::AllCaps),
        _ => None,
    }
}

/// The context gates: code, quotes, titles.
pub fn context_gate(before: &Before) -> Option<Gate> {
    if before.in_code {
        return Some(Gate::Code);
    }
    if before.in_quote {
        return Some(Gate::Quote);
    }
    if before.prev_is_title {
        return Some(Gate::AfterTitle);
    }
    None
}

/// The lexicon gates: the user's lists, the session, the app, the window (02 §4.3).
pub fn lexicon_gate(lower: &[char], lower_str: &str, ctx: &Context, personal: &Personal, window: Option<&HashSet<u64>>, p: &crate::params::Params) -> Option<Gate> {
    if personal.is_user_or_learned_word(lower_str) {
        return Some(Gate::PersonalWord);
    }
    if personal.in_session_lexicon(lower_str) {
        return Some(Gate::SessionWord);
    }
    if let Some(app) = ctx.app
        && personal.in_app_lexicon(lower_str, app, p)
    {
        return Some(Gate::AppWord);
    }
    if let Some(w) = window
        && w.contains(&hash_chars(lower))
    {
        return Some(Gate::WindowWord);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn shapes_that_are_never_corrected() {
        assert_eq!(shape_gate(&cs("v2")), Some(Gate::Digit));
        assert_eq!(shape_gate(&cs("3.14")), Some(Gate::Digit));
        assert_eq!(shape_gate(&cs("foo_bar")), Some(Gate::Symbol));
        assert_eq!(shape_gate(&cs("@handle")), Some(Gate::Symbol));
        assert_eq!(shape_gate(&cs("#tag")), Some(Gate::Symbol));
        assert_eq!(shape_gate(&cs("a/b")), Some(Gate::Symbol));
        assert_eq!(shape_gate(&cs("C:\\x")), Some(Gate::Symbol));
        assert_eq!(shape_gate(&cs("a+b")), Some(Gate::Symbol));
        assert_eq!(shape_gate(&cs("foo.bar")), Some(Gate::InnerDot));
        assert_eq!(shape_gate(&cs("etc.")), None, "a final dot is not inner");
        assert_eq!(shape_gate(&cs("Kael'thas")), Some(Gate::InnerApostrophe));
        assert_eq!(shape_gate(&cs("Kael’thas")), Some(Gate::InnerApostrophe));
        assert_eq!(shape_gate(&cs("BridgeControl")), Some(Gate::InternalCapitals));
        assert_eq!(shape_gate(&cs("iOS")), Some(Gate::InternalCapitals));
        assert_eq!(shape_gate(&cs("McDonald")), Some(Gate::InternalCapitals));
        assert_eq!(shape_gate(&cs("WoW")), Some(Gate::InternalCapitals));
        assert_eq!(shape_gate(&cs("MKO")), Some(Gate::AllCaps));
        assert_eq!(shape_gate(&cs("NASA")), Some(Gate::AllCaps));
        assert_eq!(shape_gate(&cs("HELLO")), Some(Gate::AllCaps));
        assert_eq!(shape_gate(&cs("ok")), Some(Gate::Short));
        assert_eq!(shape_gate(&cs("a")), Some(Gate::Short));
        assert_eq!(shape_gate(&cs("..")), Some(Gate::Short));
        assert_eq!(shape_gate(&cs("Thrallmar")), None);
        assert_eq!(shape_gate(&cs("mosiac")), None);
        assert_eq!(shape_gate(&cs("Veyrith")), None);
        assert_eq!(shape_gate(&cs("dogs'")), None, "a trailing apostrophe is fine");
        assert_eq!(shape_gate(&cs("école")), None);
        assert_eq!(shape_gate(&cs(&"a".repeat(33))), Some(Gate::TooLong));
    }

    #[test]
    fn field_kinds() {
        assert_eq!(field_gate(FieldKind::Code), Some(Gate::Field));
        assert_eq!(field_gate(FieldKind::UrlBar), Some(Gate::Field));
        assert_eq!(field_gate(FieldKind::Password), Some(Gate::Field));
        assert_eq!(field_gate(FieldKind::Text), None);
        assert_eq!(field_gate(FieldKind::Chat), None);
    }

    #[test]
    fn context_gates() {
        let b = Before { in_code: true, ..Default::default() };
        assert_eq!(context_gate(&b), Some(Gate::Code));
        let b = Before { in_quote: true, ..Default::default() };
        assert_eq!(context_gate(&b), Some(Gate::Quote));
        let b = Before { prev_is_title: true, ..Default::default() };
        assert_eq!(context_gate(&b), Some(Gate::AfterTitle));
        assert_eq!(context_gate(&Before::default()), None);
    }
}
