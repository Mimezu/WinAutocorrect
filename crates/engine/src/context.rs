//! What the engine is told at a word boundary and what it answers. The app fills a `Context`
//! (the text before the word, the word, the key that ended it, the layout, typing stats and the
//! window-word hashes) and gets a `Decision`: leave it, or replace it with a kind and a reason.
//! Rule: the engine never changes anything but the word just finished.
//! Doc: docs/ENGINE.md §1.

use std::collections::HashSet;

use crate::keyboard::Layout;

/// What kind of text field the word was typed in (decided by the app's context thread).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FieldKind {
    /// an ordinary text field, document or chat box
    #[default]
    Text,
    /// a chat box where Enter sends and lines are messages (continuation heuristic applies)
    Chat,
    /// terminal or code editor: nothing is corrected
    Code,
    /// address or search bar: nothing is corrected
    UrlBar,
    /// password: nothing, ever
    Password,
}

/// How the word was typed, from the hook (02 §3.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TypingStats {
    /// Backspaces pressed inside the word.
    pub backspaces: u8,
    /// Longest pause between two letters, in milliseconds.
    pub max_pause_ms: u16,
}

impl TypingStats {
    /// Confident: no Backspace, no pause above 1.5 s.
    pub fn confident(&self) -> bool {
        self.backspaces == 0 && self.max_pause_ms <= 1500
    }

    /// Hesitant: at least one Backspace inside the word.
    pub fn hesitant(&self) -> bool {
        self.backspaces > 0
    }
}

/// Everything the engine knows at a word boundary.
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    /// The text before the word in the same field (only the tail is read; may be empty).
    pub before: &'a str,
    /// The word just finished, as typed.
    pub typed: &'a str,
    /// The key that ended the word (space, punctuation, '\n').
    pub boundary: char,
    pub layout: Layout,
    pub field: FieldKind,
    /// Caps Lock is on (the hook reads it): no casing changes then.
    pub caps_lock: bool,
    /// How the word was typed; `None` when unknown (treated as neither confident nor hesitant).
    pub stats: Option<TypingStats>,
    /// Hashes (`token_hash`) of the words visible in the window and of the user's recent output there.
    pub window_words: Option<&'a HashSet<u64>>,
    /// The per-app lexicon key (process name, optionally window class), if any.
    pub app: Option<&'a str>,
    /// A prior P(French) for this window, if the app has one (per-app history); else from the layout.
    pub p_fr_prior: Option<f32>,
    /// What was typed after the word, when the word is decided again once the next word is
    /// done (read-ahead); empty at the word's own boundary. Its first word weighs in on every
    /// candidate: `htis morning` is "this morning".
    pub after: &'a str,
}

impl<'a> Context<'a> {
    /// A context with the defaults: space boundary, US-International, text field, no stats.
    pub fn new(before: &'a str, typed: &'a str) -> Context<'a> {
        Context {
            before,
            typed,
            boundary: ' ',
            layout: Layout::UsIntl,
            field: FieldKind::Text,
            caps_lock: false,
            stats: None,
            window_words: None,
            app: None,
            p_fr_prior: None,
            after: "",
        }
    }
}

/// What kind of change a replacement is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Kind {
    /// a user `typed => intended` rule
    Rule,
    /// a spelling fix (edit distance 1 or 2)
    Typo,
    /// accents restored
    Accent,
    /// casing only
    Caps,
    /// one token split into two words
    Split,
}

/// Why the engine changed the word, for the Recent corrections list and for tuning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Reason {
    UserRule,
    SentenceStart,
    EnglishI,
    TwoCapitals,
    CapsLock,
    ForcedCasing,
    DictionaryCasing,
    AccentSkeleton,
    /// a word valid only in the other language, in a strongly French context (ca -> ça)
    AccentCross,
    Distance1,
    Distance2,
    /// three slips in a long word (9+ letters)
    Distance3,
    DoubledLetter,
    MissingSpace,
    /// a contraction typed without its apostrophe (dont -> don't)
    Contraction,
    /// a French participle after its auxiliary (il a mange -> mangé)
    Participle,
    /// a French infinitive after a verb that takes one (je veux passé -> passer)
    Infinitive,
    /// a known word one slip from the word both its neighbours want (thee food -> the)
    RealWord,
    /// the space hit one letter early or late (un epomme -> une pomme, unep omme)
    SpaceShift,
    /// a / à in French (c'est a voir -> à voir, il à mangé -> a mangé)
    AGrave,
}

/// The engine's answer at a word boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    /// Nothing changes.
    Leave,
    /// Replace the word just typed with `text`.
    Replace {
        text: String,
        kind: Kind,
        /// In (0, 1]: the model's margin over the threshold, squashed; 1.0 for rules.
        confidence: f32,
        reason: Reason,
    },
}

impl Decision {
    pub fn is_replace(&self) -> bool {
        matches!(self, Decision::Replace { .. })
    }

    /// The replacement text, if any.
    pub fn text(&self) -> Option<&str> {
        match self {
            Decision::Replace { text, .. } => Some(text),
            Decision::Leave => None,
        }
    }
}
