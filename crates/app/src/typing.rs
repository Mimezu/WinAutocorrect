//! The keystroke state machine: decoded keys in, actions out. It keeps the word being typed,
//! the last ~300 characters typed in the field (memory only), the typing stats, the prepared
//! decision of the engine for the current word, and the last correction (for Backspace undo,
//! retype reverts and the accept call). It never touches Windows: the engine thread turns its
//! actions into SendInput and engine calls, and the hook thread uses `hook_verdict` to decide
//! in microseconds what to swallow.
//! Rules: a boundary is corrected only when the hook swallowed it (the engine kept up); only
//! the differing tail of a word is retyped; Backspace as the very next key within 5 s undoes;
//! no undo after Enter (the line may be gone); any shortcut, navigation key, click or focus
//! change resets the word and makes the context unknown (no sentence capital after it).
//! The sentence model's fixes (`sentence_fix`) land here too: an earlier word changes only when
//! the text from it to the caret is still what the model read, and Backspace right after puts
//! the typed words back.
//! An undo is learned only when its word is kept: Backspace right after a correction restores
//! the typed word and stops that change for the session at once (`Learn::Reject`), but counts
//! as "keep as typed" (`Learn::Revert`) only once the next word starts with the restored word
//! untouched. Edited instead (the typo was a typo too), it teaches only the hand fix
//! (`Learn::SelfCorrection`: typed -> what the user wrote there).
//! Pure parts (tested): everything here. Doc: docs/APP.md.

use engine::{Context, Decision, FieldKind, Kind, Layout, Reason, TypingStats};

/// Characters of typed text kept per field (the engine reads at most this much).
pub const BEFORE_CAP: usize = 1024;
/// Backspace undoes a correction only this soon after it.
pub const UNDO_WINDOW_MS: u64 = 5_000;
/// A sentence fix retypes from the changed word to the caret: never more than this many keys.
pub const SENTENCE_MAX_BACKSPACES: usize = 60;
/// Stands for "the text before this is unknown": a comma means mid-sentence, previous word
/// unknown, so the engine neither capitalises nor reads a previous word.
const UNKNOWN_MARK: &str = ", ";

/// What the hook decoded for one key-down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyKind {
    /// The text of the key after the composer; empty for a dead key or a key without a character.
    Text(String),
    Enter,
    Backspace,
    /// Arrows, Home/End, PgUp/PgDn, Delete, Insert, Tab, Esc.
    Nav,
    /// A key with Ctrl, left Alt or Win held.
    Shortcut,
    /// A mouse button went down.
    Mouse,
    /// IME composition or a layout change: the field is unknown now.
    Reset,
}

/// The raw key as the hook saw it, so a swallowed key can be replayed as itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawKey {
    pub vk: u32,
    pub scan: u32,
    pub extended: bool,
}

/// One decoded key-down.
#[derive(Clone, Debug)]
pub struct KeyIn {
    /// The hook's sequence number of this key.
    pub seq: u64,
    pub t_ms: u64,
    pub kind: KeyKind,
    /// The hook swallowed it: an armed boundary, or Backspace while undo was armed.
    pub swallowed: bool,
    pub caps_lock: bool,
    pub shift: bool,
    pub raw: RawKey,
}

impl KeyIn {
    pub fn new(seq: u64, t_ms: u64, kind: KeyKind) -> KeyIn {
        KeyIn { seq, t_ms, kind, swallowed: false, caps_lock: false, shift: false, raw: RawKey::default() }
    }
    pub fn swallowed(mut self) -> KeyIn {
        self.swallowed = true;
        self
    }
}

/// How a swallowed boundary goes back out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Boundary {
    /// Replayed as the real key (Space, Enter): the app sees the key it expects.
    Key(RawKey),
    /// Typed as a character (punctuation): exact whatever happened to Shift meanwhile.
    Text(char),
}

/// What the engine thread learns from a word.
#[derive(Clone, Debug, PartialEq)]
pub enum Learn {
    /// A correction stood: the next word started with no undo.
    Correction { typed: String, corrected: String },
    /// The user undid a correction (Backspace, or retyped the original at the same spot).
    Revert { typed: String, corrected: String },
    /// A word was typed and left alone.
    WordTyped { word: String, stats: TypingStats },
    /// The user undid a sentence fix: these (typed, fixed) word pairs stay as typed.
    SentenceRevert(Vec<(String, String)>),
    /// Backspace undid a correction: the change stops for this session (counted as a revert
    /// only if the word is then kept).
    Reject { typed: String, corrected: String },
    /// The user undid a correction, then wrote the word differently by hand.
    SelfCorrection { typed: String, intended: String },
    /// Finished text for the phrase tables (suggestions): a sentence once the next one starts,
    /// a chat line sent, the text of a field left. `start`: it begins a sentence.
    Phrase { text: String, start: bool, app: Option<String> },
}

/// What the engine thread must do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// The hook swallows the boundary that follows the key with this sequence number.
    Arm(u64),
    Disarm,
    /// One SendInput: Backspace × `backspaces`, `insert` as Unicode, then the boundary.
    Correct { backspaces: usize, insert: String, boundary: Boundary, typed: String, corrected: String, kind: Kind, reason: Reason },
    /// The boundary was swallowed but nothing changes: send it on.
    PassBoundary(Boundary),
    /// Restore what was typed: Backspace × `backspaces`, then `insert` (typed tail + boundary).
    Undo { backspaces: usize, insert: String, typed: String, corrected: String, pairs_count: usize },
    /// Backspace was swallowed but there is nothing to undo: send it on.
    PassBackspace(RawKey),
    /// A swallowed punctuation mark right after a taken suggestion: Backspace × `backspaces`
    /// (the space the suggestion added), then `insert`.
    Retype { backspaces: usize, insert: String },
    /// Read-ahead: the word left as typed at `at` (absolute) is `new` now that the next word
    /// is typed. Goes through `sentence_fix`, like a fix of the second look.
    ReadAhead { epoch: u64, at: usize, old: String, new: String },
    Learn(Learn),
}

/// A word ended by a space, kept until the next word ends (read-ahead).
#[derive(Clone, Debug)]
struct Held {
    epoch: u64,
    /// Absolute position (chars) of the word.
    start: usize,
    typed: String,
    /// What stands in the text: `typed`, or the engine's correction of it.
    shown: String,
    /// The context the engine read for it.
    before: String,
    stats: TypingStats,
    caps_lock: bool,
}

/// Which kinds of change are allowed (the Correction settings page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter {
    pub typos: bool,
    pub accents: bool,
    pub capitals: bool,
    pub sentence_capitals: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Filter { typos: true, accents: true, capitals: true, sentence_capitals: true }
    }
}

impl Filter {
    /// Leave instead of replacing when the kind is switched off.
    pub fn apply(&self, d: Decision) -> Decision {
        let keep = match &d {
            Decision::Leave => true,
            Decision::Replace { kind, reason, .. } => match kind {
                Kind::Rule => true,
                Kind::Typo | Kind::Split => self.typos,
                Kind::Accent => self.accents,
                Kind::Caps => self.capitals && (*reason != Reason::SentenceStart || self.sentence_capitals),
            },
        };
        if keep { d } else { Decision::Leave }
    }
}

/// Who answers "would this word change?" (the engine, or a table in tests).
pub trait Decider {
    fn decide(&self, ctx: &Context) -> Decision;
    /// "Would the word before and this one change together?" (`un epomme`, `c'est a voir`):
    /// `first`, the space and `ctx.typed`, both as typed; `ctx.before` ends before `first`.
    fn decide_pair(&self, _ctx: &Context, _first: &str) -> Decision {
        Decision::Leave
    }
    /// P(French) of the text before the caret.
    fn p_french(&self, _before: &str, _prior: Option<f32>, _layout: Layout) -> f32 {
        0.0
    }
}

impl Decider for engine::Engine {
    fn decide(&self, ctx: &Context) -> Decision {
        engine::Engine::decide(self, ctx)
    }

    fn decide_pair(&self, ctx: &Context, first: &str) -> Decision {
        engine::Engine::decide_pair(self, ctx, first)
    }

    fn p_french(&self, before: &str, prior: Option<f32>, layout: Layout) -> f32 {
        engine::Engine::p_french(self, before, prior, layout)
    }
}

/// A space typed before this punctuation goes (word ? -> word?): `.` and `,` in both languages,
/// `? ! : ;` in English only (French typography keeps a space there).
pub fn closes_tight(c: char, french: bool) -> bool {
    matches!(c, '.' | ',') || (!french && matches!(c, '?' | '!' | ':' | ';'))
}

/// The key right after a punctuation mark moved onto its word shows it was not closing
/// anything: `.NET`, `.5`, `:)`, `;-)`, `:D`. Its space comes back.
pub fn space_comes_back(punct: char, next: char) -> bool {
    next.is_alphanumeric() || (matches!(punct, ':' | ';') && matches!(next, ')' | '(' | '-' | '/' | '\\' | '|' | '[' | ']' | '*' | '\'' | '>' | '<' | '^' | '$' | '@' | '#' | '{' | '}'))
}

/// The field being typed in, as the context thread describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub kind: FieldKind,
    /// The per-app lexicon key (product name).
    pub app: Option<String>,
    pub layout: Layout,
    pub p_fr_prior: Option<f32>,
}

impl Default for Field {
    fn default() -> Self {
        Field { kind: FieldKind::Text, app: None, layout: Layout::UsIntl, p_fr_prior: None }
    }
}

#[derive(Clone, Debug, Default)]
struct WordStats {
    backspaces: u8,
    last_t: u64,
    max_pause: u16,
}

impl WordStats {
    fn letter(&mut self, t: u64, first: bool) {
        if !first {
            let pause = t.saturating_sub(self.last_t).min(u16::MAX as u64) as u16;
            self.max_pause = self.max_pause.max(pause);
        }
        self.last_t = t;
    }
    fn stats(&self) -> TypingStats {
        TypingStats { backspaces: self.backspaces, max_pause_ms: self.max_pause }
    }
}

/// The decision for the word as it stands (the hook was armed with the last key's seq).
#[derive(Clone, Debug)]
struct Armed {
    decision: Decision,
    /// The decision covers the word before too.
    pair: Option<Pair>,
}

/// The word before, when both words are decided together.
#[derive(Clone, Debug)]
struct Pair {
    /// Absolute position (chars) of the first word.
    start: usize,
    /// The first word as typed, and as it stands in the text.
    typed: String,
    shown: String,
}

#[derive(Clone, Debug)]
struct LastCorrection {
    typed: String,
    /// What the field held before the correction: `typed`, but for a pair whose first word was
    /// already corrected alone (`unep` shown as `une`).
    stood: String,
    corrected: String,
    boundary: char,
    /// A sentence fix: the text after `corrected` up to the caret (retyped by an undo), and the
    /// word pairs it changed. None / empty for a correction at the boundary.
    after: Option<String>,
    pairs: Vec<(String, String)>,
    t_ms: u64,
    /// Absolute position (chars) of the word's first character in the field text.
    start: usize,
    /// Backspace as the very next key still undoes it.
    undo_armed: bool,
    /// `Learn::Correction` was emitted (the next word started).
    accepted: bool,
}

/// An undone correction whose word may still be edited.
#[derive(Clone, Debug)]
struct PendingRevert {
    typed: String,
    corrected: String,
    /// Absolute positions (chars) of the restored word.
    start: usize,
    end: usize,
    /// Backspace went into the restored word.
    edited: bool,
}

/// The machine.
pub struct Machine {
    field: Field,
    incognito: bool,
    filter: Filter,
    /// Text typed in the field, the last `BEFORE_CAP` chars; `base` chars were dropped in front.
    before: Vec<char>,
    base: usize,
    /// The text before `before` is unknown (after a reset): a neutral marker is prepended.
    unknown: bool,
    word: Vec<char>,
    word_start: usize,
    stats: WordStats,
    armed: Option<Armed>,
    last: Option<LastCorrection>,
    ctx_buf: String,
    typed_buf: String,
    /// Changes whenever the text model starts over (focus, reset, a chat line sent): positions
    /// from an older generation mean nothing.
    epoch: u64,
    /// Words ended so far (the sentence model is asked after each).
    words_ended: u64,
    pending_revert: Option<PendingRevert>,
    /// Learning produced where no action list is at hand (a chat line sent), flushed by `key`.
    settled: Vec<Action>,
    /// Phrase learning: the absolute position where text not yet learned starts, whether it
    /// starts a sentence, and the end of a sentence closed but not yet learned (it is, once the
    /// next word starts: a Backspace right after the period can still change it).
    learn_mark: usize,
    learn_start: bool,
    sentence_close: Option<usize>,
    /// A suggestion was just taken: where the space it added ends, and whether the text is
    /// French (a space stays before ; : ! ? there).
    took: Option<(usize, bool)>,
    /// A space the user typed before punctuation was just removed: where the punctuation ends,
    /// and which it is (the next key may show it was `:)` or `.NET`, and the space comes back).
    tightened: Option<(usize, char)>,
    /// Earliest absolute char position modified by Backspace since the last `take_snap`.
    dirty_from: usize,
    /// The last word, left as typed, for the read-ahead.
    held: Option<Held>,
    /// The last two-word correction (typed, corrected, start): typing the same pair again at
    /// the same spot is a revert.
    last_pair: Option<(String, String, usize)>,
}

/// The text the sentence model reads: everything before the word being typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    pub epoch: u64,
    /// Absolute position (chars) of `text`'s first character.
    pub abs0: usize,
    pub text: String,
    /// The text before `text` is unknown.
    pub unknown: bool,
    /// Earliest absolute char position backspaced since the previous snap (`usize::MAX` = none).
    pub dirty_from: usize,
}

/// What a sentence fix sends: Backspace × `backspaces`, then `insert`.
#[derive(Clone, Debug, PartialEq)]
pub struct SentenceEdit {
    pub backspaces: usize,
    pub insert: String,
    /// The very next Backspace undoes it (the caret sits right after the retyped text).
    pub undo: bool,
}

impl Default for Machine {
    fn default() -> Self {
        Machine::new()
    }
}

/// A character that belongs to a word (letters, digits, apostrophes, hyphens, and the symbols
/// that make a token the engine leaves alone: e-mail addresses, paths, tags).
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\'' | '’' | '-' | '_' | '@' | '/' | '\\' | '#' | '&' | '+' | '*' | '=' | '~' | '^' | '%' | '$' | '|' | '<' | '>')
}

/// A key the hook may swallow as the boundary of an armed word. The machine ends a word on any
/// non-word character; these are the ones worth a correction (Enter is handled by its key).
pub fn is_boundary_char(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\r' | '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '»' | '"' | '”' | '…')
}

impl Machine {
    pub fn new() -> Machine {
        Machine {
            field: Field::default(),
            incognito: false,
            filter: Filter::default(),
            before: Vec::new(),
            base: 0,
            unknown: true,
            word: Vec::new(),
            word_start: 0,
            stats: WordStats::default(),
            armed: None,
            last: None,
            ctx_buf: String::new(),
            typed_buf: String::new(),
            epoch: 0,
            words_ended: 0,
            pending_revert: None,
            settled: vec![],
            learn_mark: 0,
            learn_start: false,
            sentence_close: None,
            took: None,
            tightened: None,
            dirty_from: usize::MAX,
            held: None,
            last_pair: None,
        }
    }

    /// Words ended so far.
    pub fn words_ended(&self) -> u64 {
        self.words_ended
    }

    /// The text before the word being typed, for the sentence model.
    pub fn snap(&self) -> Snap {
        let end = self.before.len() - self.word.len().min(self.before.len());
        Snap { epoch: self.epoch, abs0: self.base, text: self.before[..end].iter().collect(), unknown: self.unknown, dirty_from: self.dirty_from }
    }

    /// Take a snapshot for the sentence model, resetting `dirty_from`.
    pub fn take_snap(&mut self) -> Snap {
        let mut s = self.snap();
        s.dirty_from = std::mem::replace(&mut self.dirty_from, usize::MAX);
        s
    }

    /// Apply a sentence fix: `old` is the text the model read from absolute position `at` to its
    /// end, `new` what it becomes. Refused (None) when the field model started over, or the text
    /// there is no longer `old`, or too much would be retyped. Whatever was typed since (the tail)
    /// is retyped after it. A pending correction is accepted first (its learning goes to `out`).
    pub fn sentence_fix(&mut self, epoch: u64, at: usize, old: &str, new: &str, pairs: Vec<(String, String)>, t_ms: u64, out: &mut Vec<Action>) -> Option<SentenceEdit> {
        if epoch != self.epoch || at < self.base || old.contains('\n') || new.contains('\n') {
            return None;
        }
        let rel = at - self.base;
        let old_c: Vec<char> = old.chars().collect();
        if rel + old_c.len() > self.before.len() || self.before[rel..rel + old_c.len()] != old_c[..] {
            return None;
        }
        let tail: Vec<char> = self.before[rel + old_c.len()..].to_vec();
        if tail.contains(&'\n') {
            return None;
        }
        let old_full = &self.before[rel..];
        let new_full: Vec<char> = new.chars().chain(tail.iter().copied()).collect();
        let p = old_full.iter().zip(new_full.iter()).take_while(|(a, b)| a == b).count();
        let backspaces = old_full.len() - p;
        if backspaces == 0 || backspaces > SENTENCE_MAX_BACKSPACES {
            return None;
        }
        let insert: String = new_full[p..].iter().collect();
        self.accept_pending(out);
        if self.armed.take().is_some() {
            out.push(Action::Disarm);
        }
        let new_len = new.chars().count();
        let delta = new_len as isize - old_c.len() as isize;
        let shift_pos = |pos: usize| -> usize {
            if pos >= at + old_c.len() {
                (pos as isize + delta).max(at as isize) as usize
            } else if pos > at {
                at + new_len.min(pos - at)
            } else {
                pos
            }
        };
        self.learn_mark = shift_pos(self.learn_mark);
        if let Some(sc) = self.sentence_close {
            self.sentence_close = Some(shift_pos(sc));
        }
        self.before.truncate(rel);
        for &c in &new_full {
            self.push_before(c);
        }
        if !self.word.is_empty() {
            self.word_start = self.abs_len() - self.word.len();
        }
        let undo = self.word.is_empty() && !tail.contains(&'\n');
        // (`typed` / `corrected` span from the first changed word to the end of what was read;
        // `after` is the rest, typed since)
        self.last = Some(LastCorrection { typed: old.to_string(), corrected: new.to_string(), boundary: ' ', stood: old.to_string(), after: Some(tail.iter().collect()), pairs, t_ms, start: at, undo_armed: undo, accepted: false });
        Some(SentenceEdit { backspaces, insert, undo })
    }

    pub fn set_filter(&mut self, f: Filter) {
        self.filter = f;
    }

    pub fn set_incognito(&mut self, on: bool) {
        self.incognito = on;
    }

    pub fn field(&self) -> &Field {
        &self.field
    }

    /// The layout changed under the same field (Win+Space).
    pub fn set_layout(&mut self, layout: Layout) {
        self.field.layout = layout;
    }

    /// The word being typed, as typed.
    pub fn word(&self) -> String {
        self.word.iter().collect()
    }

    /// The text typed in the field so far (what the engine sees as `before` plus the word).
    pub fn text(&self) -> String {
        self.before.iter().collect()
    }

    /// The field's length in characters when the model has followed it since it was empty
    /// (an empty field at focus, or Enter in a chat box); None after a reset, when the text
    /// before what was typed is unknown.
    pub fn field_len(&self) -> Option<usize> {
        (!self.unknown).then(|| self.abs_len())
    }

    /// Focus landed in a field: everything resets. `empty`: the caret is at the start of an
    /// empty field (the first word takes a sentence capital); `None` = unknown.
    pub fn focus(&mut self, field: Field, empty: Option<bool>, out: &mut Vec<Action>) {
        self.emit_phrase(self.abs_len(), out);
        self.field = field;
        self.accept_pending(out);
        self.pending_revert = None;
        self.before.clear();
        self.base = 0;
        self.epoch += 1;
        self.unknown = empty != Some(true);
        self.learn_mark = 0;
        self.learn_start = empty == Some(true);
        self.sentence_close = None;
        self.clear_word();
        self.last = None;
        self.last_pair = None;
        self.dirty_from = usize::MAX;
    }

    /// Feed one key. Actions go to `out` in order.
    pub fn key(&mut self, k: KeyIn, d: &dyn Decider, out: &mut Vec<Action>) {
        self.key_inner(k, d, out);
        out.append(&mut self.settled);
    }

    fn key_inner(&mut self, k: KeyIn, d: &dyn Decider, out: &mut Vec<Action>) {
        let took = self.took.take();
        if let (Some((at, french)), KeyKind::Text(s)) = (took, &k.kind)
            && at == self.abs_len()
            && self.word.is_empty()
            && self.before.last() == Some(&' ')
            && let Some(c) = s.chars().next().filter(|_| s.chars().count() == 1)
            && (matches!(c, '.' | ',' | ')' | ']' | '}' | '…') || (!french && matches!(c, ';' | ':' | '!' | '?')))
        {
            // (punctuation right after a taken suggestion: it goes where the space is; the
            // hook swallowed it, armed by the take)
            self.before.pop();
            if k.swallowed {
                out.push(Action::Retype { backspaces: 1, insert: c.to_string() });
            } else {
                // (it reached the app after the space: take both back)
                out.push(Action::Retype { backspaces: 2, insert: c.to_string() });
            }
            self.disarm_key();
            self.push_boundary_key(c, k.shift);
            self.tightened = Some((self.abs_len(), c));
            return;
        }
        if self.space_before_punctuation(&k, d, out) {
            return;
        }
        match k.kind.clone() {
            KeyKind::Text(s) => {
                if k.swallowed {
                    // the boundary of an armed word: one character, or nothing useful
                    match s.chars().next() {
                        Some(c) if !is_word_char(c) => self.end_word(c, &k, d, out),
                        _ => out.push(Action::PassBoundary(Boundary::Key(k.raw))),
                    }
                    return;
                }
                if s.is_empty() {
                    // a dead key or a key without a character: the hook disarmed on it
                    self.disarm_key();
                    return;
                }
                for c in s.chars() {
                    if is_word_char(c) {
                        self.letter(c, &k, d, out);
                    } else {
                        self.end_word(c, &k, d, out);
                    }
                }
            }
            KeyKind::Enter => self.end_word('\n', &k, d, out),
            KeyKind::Backspace => self.backspace(&k, d, out),
            KeyKind::Nav | KeyKind::Shortcut | KeyKind::Mouse | KeyKind::Reset => self.reset(out),
        }
    }

    /// `word ?` -> `word?`: a space the user typed between a word and closing punctuation goes
    /// (the key already reached the app: two Backspaces, then the mark). The next key may bring
    /// the space back (`:)`, `.NET`). True when the key was handled here.
    fn space_before_punctuation(&mut self, k: &KeyIn, d: &dyn Decider, out: &mut Vec<Action>) -> bool {
        let KeyKind::Text(s) = &k.kind else {
            self.tightened = None;
            return false;
        };
        let one = s.chars().next().filter(|_| s.chars().count() == 1);
        let tightened = self.tightened.take();
        if k.swallowed || !self.word.is_empty() || !matches!(self.field.kind, FieldKind::Text | FieldKind::Chat) {
            return false;
        }
        let Some(c) = one else { return false };
        let n = self.before.len();
        if let Some((at, p)) = tightened
            && at == self.abs_len()
            && self.before.last() == Some(&p)
            && space_comes_back(p, c)
        {
            // (the mark was not closing anything: the space comes back, then the key as usual)
            self.before.pop();
            self.push_before(' ');
            self.push_before(p);
            out.push(Action::Retype { backspaces: 2, insert: format!(" {p}{c}") });
            return false;
        }
        if n < 2 || self.before[n - 1] != ' ' || !self.before[n - 2].is_alphanumeric() || !matches!(c, '.' | ',' | '?' | '!' | ':' | ';') {
            return false;
        }
        let french = matches!(c, '?' | '!' | ':' | ';') && {
            self.ctx_buf.clear();
            if self.unknown {
                self.ctx_buf.push_str(UNKNOWN_MARK);
            }
            self.ctx_buf.extend(self.before.iter());
            d.p_french(&self.ctx_buf, self.field.p_fr_prior, self.field.layout) > 0.5
        };
        if !closes_tight(c, french) {
            return false;
        }
        self.before.pop();
        self.disarm_key();
        out.push(Action::Retype { backspaces: 2, insert: c.to_string() });
        self.push_boundary_key(c, k.shift);
        self.tightened = Some((self.abs_len(), c));
        true
    }

    /// A correction was skipped by the engine thread after all (the field changed under us):
    /// the model follows the field, which kept the typed word.
    pub fn correction_skipped(&mut self, typed: &str, corrected: &str) {
        let before: String = self.before.iter().collect();
        if let Some(last) = &self.last
            && last.after.is_none()
            && last.typed == typed
            && last.corrected == corrected
        {
            let n = corrected.chars().count() + 1;
            let b = last.boundary;
            let cut = before.chars().count().saturating_sub(n);
            self.before.truncate(cut);
            self.before.extend(last.stood.chars());
            self.before.push(b);
            self.last = None;
            self.last_pair = None;
        }
    }

    /// A new word starts (or the line was sent): an undone correction whose word is still
    /// as restored is a revert now. One being edited waits for its word to end, unless the
    /// user went elsewhere.
    fn settle_revert(&mut self, out: &mut Vec<Action>) {
        let Some(p) = self.pending_revert.take() else { return };
        if p.edited {
            if self.abs_len() == p.start {
                // (the word was deleted whole and is being retyped from its start)
                self.pending_revert = Some(p);
            }
            return;
        }
        out.push(Action::Learn(Learn::Revert { typed: p.typed, corrected: p.corrected }));
    }

    fn disarm_key(&mut self) {
        self.armed = None;
        if let Some(l) = &mut self.last {
            l.undo_armed = false;
        }
    }

    fn clear_word(&mut self) {
        self.word.clear();
        self.stats = WordStats::default();
        self.armed = None;
    }

    fn accept_pending(&mut self, out: &mut Vec<Action>) {
        if let Some(l) = &mut self.last
            && !l.accepted
        {
            l.accepted = true;
            l.undo_armed = false;
            if !self.incognito && l.pairs.is_empty() {
                out.push(Action::Learn(Learn::Correction { typed: l.typed.clone(), corrected: l.corrected.clone() }));
            }
        }
    }

    fn reset(&mut self, out: &mut Vec<Action>) {
        self.accept_pending(out);
        self.pending_revert = None;
        // (the caret may be going back to fix something: only a closed sentence is learned)
        if let Some(end) = self.sentence_close.take() {
            self.emit_phrase(end, out);
        }
        self.learn_mark = 0;
        self.learn_start = false;
        self.before.clear();
        self.base = 0;
        self.epoch += 1;
        self.unknown = true;
        self.clear_word();
        self.last = None;
        self.last_pair = None;
        self.dirty_from = usize::MAX;
    }

    fn push_before(&mut self, c: char) {
        self.before.push(c);
        if self.before.len() > BEFORE_CAP {
            let min_drop = self.before.len() - BEFORE_CAP;
            let max_drop = (self.before.len() - self.word.len()).min(min_drop + 350);
            let mut drop = min_drop;
            if let Some(p) = (min_drop..max_drop).find(|&i| matches!(self.before[i], '.' | '!' | '?' | '\n')) {
                let mut k = p + 1;
                while k < max_drop && self.before[k].is_whitespace() {
                    k += 1;
                }
                if k < self.before.len() - self.word.len() {
                    drop = k;
                }
            }
            self.before.drain(..drop);
            self.base += drop;
        }
    }

    /// Where the typed text kept starts in the field (chars).
    pub fn base(&self) -> usize {
        self.base
    }

    fn abs_len(&self) -> usize {
        self.base + self.before.len()
    }

    fn letter(&mut self, c: char, k: &KeyIn, d: &dyn Decider, out: &mut Vec<Action>) {
        let first = self.word.is_empty();
        if first {
            self.settle_revert(out);
            self.accept_pending(out);
            if let Some(end) = self.sentence_close.take() {
                self.emit_phrase(end, out);
            }
            self.word_start = self.abs_len();
        } else if let Some(l) = &mut self.last {
            l.undo_armed = false;
        }
        self.stats.letter(k.t_ms, first);
        self.word.push(c);
        self.push_before(c);
        self.decide(k.seq, k.caps_lock, d, out);
    }

    /// Run the engine on the word as it stands and arm the hook when it would change.
    fn decide(&mut self, seq: u64, caps_lock: bool, d: &dyn Decider, out: &mut Vec<Action>) {
        let n = self.word.len();
        self.ctx_buf.clear();
        if self.unknown {
            self.ctx_buf.push_str(UNKNOWN_MARK);
        }
        self.ctx_buf.extend(self.before[..self.before.len() - n].iter());
        self.typed_buf.clear();
        self.typed_buf.extend(self.word.iter());
        let ctx = Context {
            before: &self.ctx_buf,
            typed: &self.typed_buf,
            boundary: ' ',
            layout: self.field.layout,
            field: self.field.kind,
            caps_lock,
            stats: Some(self.stats.stats()),
            window_words: None,
            app: self.field.app.as_deref(),
            p_fr_prior: self.field.p_fr_prior,
            after: "",
        };
        // (both words together first: what each would become alone is a guess at half a slip)
        let pair = self.pair();
        let together = match &pair {
            Some(p) => {
                let at = self.ctx_buf.len() - p.shown.len() - 1;
                self.filter.apply(d.decide_pair(&Context { before: &self.ctx_buf[..at], ..ctx }, &p.typed))
            }
            None => Decision::Leave,
        };
        let (decision, pair) = if together.is_replace() { (together, pair) } else { (self.filter.apply(d.decide(&ctx)), None) };
        if decision.is_replace() {
            out.push(Action::Arm(seq));
            self.armed = Some(Armed { decision, pair });
        } else {
            self.armed = None;
        }
    }

    /// The word before the one being typed, when one space separates them and nothing changed
    /// there since it ended.
    fn pair(&self) -> Option<Pair> {
        let h = self.held.as_ref()?;
        if h.epoch != self.epoch || self.pending_revert.is_some() {
            return None;
        }
        let shown: Vec<char> = h.shown.chars().collect();
        let rest = &self.before[..self.before.len() - self.word.len()];
        let (space, rest) = rest.split_last()?;
        if *space != ' ' || !rest.ends_with(&shown) {
            return None;
        }
        let rel = rest.len() - shown.len();
        if rel > 0 && is_word_char(rest[rel - 1]) {
            return None;
        }
        Some(Pair { start: self.base + rel, typed: h.typed.clone(), shown: h.shown.clone() })
    }

    fn end_word(&mut self, c: char, k: &KeyIn, d: &dyn Decider, out: &mut Vec<Action>) {
        let held = self.held.take();
        let boundary = if c == ' ' || c == '\n' { Boundary::Key(k.raw) } else { Boundary::Text(c) };
        if self.word.is_empty() {
            if k.swallowed {
                out.push(Action::PassBoundary(boundary));
            }
            // (`ca. 1850`: the date comes after a period and a space)
            if c == ' ' && self.before.last() == Some(&'.') {
                self.held = held.filter(|h| h.typed.eq_ignore_ascii_case("ca"));
            }
            self.disarm_key();
            self.push_boundary_key(c, k.shift);
            return;
        }
        self.words_ended += 1;
        let typed: String = self.word.iter().collect();
        // (an edited restored word ends here: the hand fix is learned; one left as restored
        // waits for the next word)
        if self.pending_revert.as_ref().is_some_and(|p| p.edited)
            && let Some(p) = self.pending_revert.take()
            && self.word_start == p.start
            && !self.incognito
        {
            let t = typed.to_lowercase();
            if t != p.typed.to_lowercase() && t != p.corrected.to_lowercase() {
                out.push(Action::Learn(Learn::SelfCorrection { typed: p.typed, intended: typed.clone() }));
            }
        }
        // a retype revert: the corrected word was deleted and the original typed at the same spot
        let retype = self.last.as_ref().is_some_and(|l| l.after.is_none() && l.start == self.word_start && l.typed == typed);
        if retype {
            let l = self.last.take().unwrap();
            if !self.incognito {
                out.push(Action::Learn(Learn::Revert { typed: l.typed, corrected: l.corrected }));
            }
            if k.swallowed {
                out.push(Action::PassBoundary(boundary));
            }
            self.clear_word();
            self.push_boundary_key(c, k.shift);
            return;
        }
        // (the hook swallowed only if the armed seq was the last decoded key: the machine's
        // armed decision is for this very word)
        let armed = self.armed.take();
        let (mut decision, pair) = match armed {
            Some(a) if k.swallowed => (Some(a.decision), a.pair),
            _ => (None, None),
        };
        if let (Some(p), Some(Decision::Replace { text, kind, reason, .. })) = (pair, &decision) {
            let both = format!("{} {typed}", p.typed);
            if self.last_pair.as_ref().is_some_and(|(t, _, at)| *t == both && *at == p.start) {
                // (typed again at the same spot after the correction was deleted: they mean it)
                let (typed, corrected, _) = self.last_pair.take().unwrap();
                if !self.incognito {
                    out.push(Action::Learn(Learn::Revert { typed, corrected }));
                }
                decision = None;
            } else {
                let (text, kind, reason) = (text.clone(), *kind, *reason);
                self.correct_pair(p, both, text, boundary, c, k, kind, reason, out);
                return;
            }
        }
        if let Some(Decision::Replace { text, kind, reason, .. }) = decision {
            let corrected = text;
            let held_before = ((c == ' ' || (c == '.' && typed.eq_ignore_ascii_case("ca"))) && self.pending_revert.is_none()).then(|| self.context_before_word());
            let prefix = common_prefix(&typed, &corrected);
            let backspaces = typed.chars().count() - prefix;
            let mut insert: String = corrected.chars().skip(prefix).collect();
            if let Boundary::Text(b) = boundary {
                insert.push(b);
            }
            // the model follows the field
            let cut = self.before.len() - self.word.len();
            self.before.truncate(cut);
            for ch in corrected.chars() {
                self.push_before(ch);
            }
            self.last = Some(LastCorrection { typed: typed.clone(), stood: typed.clone(), corrected: corrected.clone(), boundary: c, after: None, pairs: vec![], t_ms: k.t_ms, start: self.word_start, undo_armed: c != '\n', accepted: false });
            out.push(Action::Correct { backspaces, insert, boundary, typed: typed.clone(), corrected: corrected.clone(), kind, reason });
            self.read_ahead(held, k.t_ms, d, out);
            if let Some(before) = held_before {
                self.held = Some(Held { epoch: self.epoch, start: self.word_start, typed, shown: corrected, before, stats: self.stats.stats(), caps_lock: k.caps_lock });
            }
        } else {
            self.read_ahead(held, k.t_ms, d, out);
            // (kept for the next word: one ended by a space, in a field the engine corrects)
            if (c == ' ' || (c == '.' && typed.eq_ignore_ascii_case("ca"))) && self.pending_revert.is_none() {
                let before = self.context_before_word();
                self.held = Some(Held { epoch: self.epoch, start: self.word_start, typed: typed.clone(), shown: typed.clone(), before, stats: self.stats.stats(), caps_lock: k.caps_lock });
            }
            self.accept_pending(out);
            if !self.incognito {
                out.push(Action::Learn(Learn::WordTyped { word: typed, stats: self.stats.stats() }));
            }
            if k.swallowed {
                out.push(Action::PassBoundary(boundary));
            }
            self.last = None;
        }
        self.clear_word();
        self.push_boundary_key(c, k.shift);
    }

    /// The word just ended and the one before it change together: one correction over both, so
    /// Enter sends it corrected and one Backspace puts back what was typed.
    #[allow(clippy::too_many_arguments)]
    fn correct_pair(&mut self, p: Pair, typed: String, corrected: String, boundary: Boundary, c: char, k: &KeyIn, kind: Kind, reason: Reason, out: &mut Vec<Action>) {
        let stood: String = self.before[p.start - self.base..].iter().collect();
        let prefix = common_prefix(&stood, &corrected);
        let backspaces = stood.chars().count() - prefix;
        let mut insert: String = corrected.chars().skip(prefix).collect();
        if let Boundary::Text(b) = boundary {
            insert.push(b);
        }
        self.accept_pending(out);
        self.before.truncate(p.start - self.base);
        let before = if self.unknown { UNKNOWN_MARK.to_string() } else { String::new() } + &self.before.iter().collect::<String>();
        self.word.clear();
        for ch in corrected.chars() {
            self.push_before(ch);
        }
        self.dirty_from = self.dirty_from.min(p.start);
        self.last = Some(LastCorrection { typed: typed.clone(), stood, corrected: corrected.clone(), boundary: c, after: None, pairs: vec![], t_ms: k.t_ms, start: p.start, undo_armed: c != '\n', accepted: false });
        self.last_pair = Some((typed.clone(), corrected.clone(), p.start));
        // (the new second word is the next one's neighbour)
        if c == ' '
            && let Some((first, second)) = corrected.split_once(' ')
        {
            let start = p.start + first.chars().count() + 1;
            self.held = Some(Held { epoch: self.epoch, start, typed: second.to_string(), shown: second.to_string(), before: format!("{before}{first} "), stats: self.stats.stats(), caps_lock: k.caps_lock });
        }
        out.push(Action::Correct { backspaces, insert, boundary, typed, corrected, kind, reason });
        self.clear_word();
        self.push_boundary_key(c, k.shift);
    }

    /// The context the engine reads before the current word (the unknown-start mark included).
    fn context_before_word(&self) -> String {
        let mut before = String::new();
        if self.unknown {
            before.push_str(UNKNOWN_MARK);
        }
        before.extend(self.before[..self.before.len() - self.word.len()].iter());
        before
    }

    /// Read-ahead: decide `held`, the word before the one just ended, again with that word
    /// after it. Only when nothing changed between them since (one space, the word as it was
    /// left). A word left as typed may be corrected; a corrected word may switch to another
    /// correction (`ofr` -> of, then for once `kids` follows), never back to what was typed, but for
    /// `ca` (a date after it makes it circa).
    fn read_ahead(&mut self, held: Option<Held>, _t_ms: u64, d: &dyn Decider, out: &mut Vec<Action>) {
        let Some(h) = held else { return };
        let shown: Vec<char> = h.shown.chars().collect();
        if h.epoch != self.epoch || h.start < self.base || self.word_start <= h.start + shown.len() {
            return;
        }
        let rel = h.start - self.base;
        let gap = self.word_start - h.start - shown.len();
        let boundary = match self.before.get(rel + shown.len()..rel + shown.len() + gap) {
            Some([' ']) => ' ',
            Some(['.', ' ']) if h.typed.eq_ignore_ascii_case("ca") => '.',
            _ => return,
        };
        if self.before.get(rel..rel + shown.len()) != Some(&shown[..]) {
            return;
        }
        // (the word just ended as it now stands, and the space that ends it)
        let mut after: String = self.before[rel + shown.len() + gap..].iter().collect();
        after.push(' ');
        let ctx = Context {
            before: &h.before,
            typed: &h.typed,
            boundary,
            layout: self.field.layout,
            field: self.field.kind,
            caps_lock: h.caps_lock,
            stats: Some(h.stats),
            window_words: None,
            app: self.field.app.as_deref(),
            p_fr_prior: self.field.p_fr_prior,
            after: &after,
        };
        let new = match self.filter.apply(d.decide(&ctx)) {
            Decision::Replace { text, .. } if !text.contains(char::is_whitespace) => text,
            Decision::Leave if h.typed.eq_ignore_ascii_case("ca") => h.typed.clone(),
            _ => return,
        };
        if new.to_lowercase() != h.shown.to_lowercase() && (h.shown == h.typed || new != h.typed || h.typed.eq_ignore_ascii_case("ca")) {
            out.push(Action::ReadAhead { epoch: h.epoch, at: h.start, old: h.shown, new });
        }
    }

    fn push_boundary(&mut self, c: char) {
        self.push_boundary_key(c, false);
    }

    fn push_boundary_key(&mut self, c: char, shift: bool) {
        if c == '\n' && self.field.kind == FieldKind::Chat && !shift {
            // Enter sent the message: the box is empty now
            let mut out = vec![];
            self.settle_revert(&mut out);
            self.emit_phrase(self.abs_len(), &mut out);
            self.settled.extend(out);
            self.before.clear();
            self.base = 0;
            self.epoch += 1;
            self.unknown = false;
            self.learn_mark = 0;
            self.learn_start = true;
            self.sentence_close = None;
            if let Some(l) = &mut self.last {
                l.undo_armed = false;
            }
            return;
        }
        self.push_before(c);
        if matches!(c, '.' | '!' | '?' | '\n' | '…') {
            self.sentence_close = Some(self.abs_len());
        }
    }

    /// Hand the text from the learn mark to `end` (absolute) to the phrase tables.
    fn emit_phrase(&mut self, end: usize, out: &mut Vec<Action>) {
        let from = self.learn_mark.max(self.base);
        let start = self.learn_start && from == self.learn_mark;
        if end > from && end <= self.abs_len() && !self.incognito && matches!(self.field.kind, FieldKind::Text | FieldKind::Chat) {
            let text: String = self.before[from - self.base..end - self.base].iter().collect();
            if text.split_whitespace().nth(1).is_some() {
                out.push(Action::Learn(Learn::Phrase { text, start, app: self.field.app.clone() }));
            }
        }
        self.learn_mark = end.max(self.learn_mark);
        self.learn_start = true;
    }

    /// The text before the word being typed and the word, for suggestions (the same context
    /// the engine reads at a boundary).
    pub fn suggest_context(&self) -> (String, String) {
        let n = self.word.len();
        let mut before = String::new();
        if self.unknown {
            before.push_str(UNKNOWN_MARK);
        }
        before.extend(self.before[..self.before.len() - n].iter());
        (before, self.word.iter().collect())
    }

    /// The user took a suggestion (Tab): `word` replaces the word being typed (or comes as the
    /// next word), with a space after it. Returns (Backspaces, text to type); None when it no
    /// longer fits what is typed.
    pub fn accept_suggestion(&mut self, word: &str, french: bool, out: &mut Vec<Action>) -> Option<(usize, String)> {
        let typed: String = self.word.iter().collect();
        if word.is_empty() || word.chars().count() <= typed.chars().count() || !word.to_lowercase().starts_with(&typed.to_lowercase()) {
            return None;
        }
        if typed.is_empty() {
            if self.before.last().is_some_and(|&c| c != ' ') {
                return None;
            }
            self.settle_revert(out);
            self.accept_pending(out);
            if let Some(end) = self.sentence_close.take() {
                self.emit_phrase(end, out);
            }
            self.word_start = self.abs_len();
        }
        let p = common_prefix(&typed, word);
        let backspaces = typed.chars().count() - p;
        let mut insert: String = word.chars().skip(p).collect();
        insert.push(' ');
        let cut = self.before.len() - self.word.len();
        self.before.truncate(cut);
        for c in word.chars() {
            self.push_before(c);
        }
        self.words_ended += word.split_whitespace().count().max(1) as u64;
        self.last = None;
        self.clear_word();
        self.push_boundary(' ');
        self.took = Some((self.abs_len(), french));
        Some((backspaces, insert))
    }

    fn backspace(&mut self, k: &KeyIn, d: &dyn Decider, out: &mut Vec<Action>) {
        if k.swallowed {
            let undo = self.last.as_ref().is_some_and(|l| l.undo_armed && !l.accepted && k.t_ms.saturating_sub(l.t_ms) <= UNDO_WINDOW_MS);
            if undo {
                let l = self.last.take().unwrap();
                let after = l.after.clone().unwrap_or_else(|| l.boundary.to_string());
                let n_after = after.chars().count();
                let prefix = common_prefix(&l.typed, &l.corrected);
                let backspaces = l.corrected.chars().count() - prefix + n_after;
                let mut insert: String = l.typed.chars().skip(prefix).collect();
                insert.push_str(&after);
                let cut = self.before.len().saturating_sub(l.corrected.chars().count() + n_after);
                self.before.truncate(cut);
                for ch in l.typed.chars().chain(after.chars()) {
                    self.push_before(ch);
                }
                self.clear_word();
                let pairs_count = l.pairs.len().max(1);
                out.push(Action::Undo { backspaces, insert, typed: l.typed.clone(), corrected: l.corrected.clone(), pairs_count });
                if l.pairs.is_empty() {
                    // (the change stops now; "keep as typed" waits until the word is kept)
                    out.push(Action::Learn(Learn::Reject { typed: l.typed.clone(), corrected: l.corrected.clone() }));
                    if !self.incognito {
                        let end = l.start + l.typed.chars().count();
                        self.pending_revert = Some(PendingRevert { typed: l.typed, corrected: l.corrected, start: l.start, end, edited: false });
                    }
                } else {
                    // (a session suppression, not learning: kept even in incognito)
                    out.push(Action::Learn(Learn::SentenceRevert(l.pairs)));
                }
                return;
            }
            out.push(Action::PassBackspace(k.raw));
        }
        self.disarm_key();
        let len = self.abs_len();
        if let Some(p) = &mut self.pending_revert
            && len <= p.end
            && len > 0
        {
            // (this Backspace deletes a letter of the restored word)
            p.edited = true;
        }
        if self.sentence_close.is_some_and(|e| len <= e) {
            self.sentence_close = None;
        }
        if len > 0 && len - 1 < self.learn_mark {
            // (deleting into text already learned: what follows is learned again, mid-sentence)
            self.learn_mark = len - 1;
            self.learn_start = false;
        }
        if !self.word.is_empty() {
            self.word.pop();
            self.before.pop();
            self.dirty_from = self.dirty_from.min(self.abs_len());
            self.stats.backspaces = self.stats.backspaces.saturating_add(1);
        } else if self.before.pop().is_some() {
            self.dirty_from = self.dirty_from.min(self.abs_len());
            // deleting into earlier text: the word is whatever word characters now end the field
            let mut n = 0;
            while n < self.before.len() && is_word_char(self.before[self.before.len() - 1 - n]) {
                n += 1;
            }
            self.word = self.before[self.before.len() - n..].to_vec();
            self.word_start = self.abs_len() - n;
            self.stats.backspaces = self.stats.backspaces.saturating_add(1);
            self.stats.last_t = k.t_ms;
        }
        if self.word.is_empty() {
            self.stats = WordStats::default();
            self.armed = None;
        } else {
            // the word changed: decide again, so "tehx" Backspace Space still corrects "teh"
            self.decide(k.seq, k.caps_lock, d, out);
        }
    }
}

/// Length in chars of the common prefix.
pub fn common_prefix(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

// --- the hook's decision, as a pure function -------------------------------------------------

/// What the hook knows when a real key goes down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HookState {
    /// Sequence number the engine armed (`u64::MAX` = none).
    pub armed_seq: u64,
    /// Sequence number of the last decoded key-down.
    pub last_char_seq: u64,
    pub undo_armed: bool,
    /// A correction is in flight.
    pub holding: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookVerdict {
    Pass,
    /// Queue it; the engine thread replays it after the correction.
    Hold,
    SwallowBoundary,
    SwallowUndo,
    Shortcut,
}

/// The one decision the hook makes for a real key-down. `boundary`: the key is Enter or decoded
/// to a boundary character. `replay`: the key is one of ours coming back (never held again).
pub fn hook_verdict(st: &HookState, boundary: bool, backspace: bool, shortcut: bool, replay: bool) -> HookVerdict {
    if st.holding && !replay {
        return HookVerdict::Hold;
    }
    if shortcut {
        return HookVerdict::Shortcut;
    }
    if boundary && st.armed_seq != u64::MAX && st.armed_seq == st.last_char_seq {
        return HookVerdict::SwallowBoundary;
    }
    if backspace && st.undo_armed {
        return HookVerdict::SwallowUndo;
    }
    HookVerdict::Pass
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A table of corrections: typed (lowercase) -> corrected.
    struct Table(HashMap<&'static str, (&'static str, Kind, Reason)>);

    impl Decider for Table {
        fn decide(&self, ctx: &Context) -> Decision {
            let lower = ctx.typed.to_lowercase();
            // (in doubt alone; the word after settles it)
            if lower == "htis" {
                return if ctx.after.starts_with("morning") { Decision::Replace { text: "this".into(), kind: Kind::Typo, confidence: 0.9, reason: Reason::Distance1 } } else { Decision::Leave };
            }
            // (a first answer the word after switches; the word after never takes it back)
            if lower == "ofr" {
                let text = if ctx.after.starts_with("kids") { "for" } else if ctx.after.starts_with("zzz") { return Decision::Leave } else { "of" };
                return Decision::Replace { text: text.into(), kind: Kind::Typo, confidence: 0.9, reason: Reason::Distance1 };
            }
            if let Some((to, kind, reason)) = self.0.get(lower.as_str()) {
                return Decision::Replace { text: to.to_string(), kind: *kind, confidence: 0.9, reason: *reason };
            }
            // a sentence capital when the engine sees a sentence start
            if ctx.before.trim().is_empty() || ctx.before.trim_end().ends_with(['.', '\n']) {
                let mut cs = ctx.typed.chars();
                if let Some(f) = cs.next()
                    && f.is_lowercase()
                    && ctx.typed.chars().count() > 2
                {
                    let text: String = f.to_uppercase().chain(cs).collect();
                    return Decision::Replace { text, kind: Kind::Caps, confidence: 0.9, reason: Reason::SentenceStart };
                }
            }
            Decision::Leave
        }

        fn p_french(&self, before: &str, _prior: Option<f32>, _layout: Layout) -> f32 {
            if before.to_lowercase().contains("bonjour") { 0.9 } else { 0.1 }
        }
    }

    fn table() -> Table {
        let mut m = HashMap::new();
        m.insert("teh", ("the", Kind::Typo, Reason::Distance1));
        m.insert("ecole", ("école", Kind::Accent, Reason::AccentSkeleton));
        m.insert("thorne", ("Throne", Kind::Typo, Reason::Distance1));
        m.insert("ios", ("iOS", Kind::Caps, Reason::ForcedCasing));
        Table(m)
    }

    /// A tiny driver: types text through the machine with a hook model, applying the actions
    /// to a fake field. Keys arrive 100 ms apart unless the test moves the clock.
    struct Drive {
        m: Machine,
        d: Table,
        seq: u64,
        t: u64,
        hook: HookState,
        field: String,
        actions: Vec<Action>,
    }

    impl Drive {
        fn new() -> Drive {
            let mut m = Machine::new();
            let mut out = vec![];
            m.focus(Field::default(), Some(true), &mut out);
            Drive { m, d: table(), seq: 0, t: 0, hook: HookState { armed_seq: u64::MAX, ..Default::default() }, field: String::new(), actions: vec![] }
        }

        fn feed(&mut self, kind: KeyKind) {
            self.seq += 1;
            self.t += 100;
            let decoded = matches!(kind, KeyKind::Text(_) | KeyKind::Enter | KeyKind::Backspace);
            let boundary = match &kind {
                KeyKind::Enter => true,
                KeyKind::Text(s) => s.chars().next().is_some_and(is_boundary_char),
                _ => false,
            };
            let v = hook_verdict(&self.hook, boundary, kind == KeyKind::Backspace, kind == KeyKind::Shortcut, false);
            // the hook's own bookkeeping
            self.hook.undo_armed = false;
            if decoded {
                self.hook.last_char_seq = self.seq;
            }
            let swallowed = matches!(v, HookVerdict::SwallowBoundary | HookVerdict::SwallowUndo);
            if !swallowed {
                self.hook.armed_seq = u64::MAX;
                // the app gets the key
                match &kind {
                    KeyKind::Text(s) => self.field.push_str(s),
                    KeyKind::Enter => self.field.push('\n'),
                    KeyKind::Backspace => {
                        self.field.pop();
                    }
                    _ => {}
                }
            }
            // (the real key the hook saw: vk 13 is Enter, 32 is Space)
            let vk = if kind == KeyKind::Enter { 13 } else { 32 };
            let k = KeyIn { seq: self.seq, t_ms: self.t, kind, swallowed, caps_lock: false, shift: false, raw: RawKey { vk, scan: 7, extended: false } };
            let mut out = vec![];
            self.m.key(k, &self.d, &mut out);
            let key_char = |r: &RawKey| if r.vk == 13 { '\n' } else { ' ' };
            for a in &out {
                match a {
                    Action::Arm(s) => self.hook.armed_seq = *s,
                    Action::Disarm => self.hook.armed_seq = u64::MAX,
                    Action::Correct { backspaces, insert, boundary, .. } => {
                        self.hook.armed_seq = u64::MAX;
                        for _ in 0..*backspaces {
                            self.field.pop();
                        }
                        self.field.push_str(insert);
                        if let Boundary::Key(r) = boundary {
                            self.field.push(key_char(r));
                        }
                        self.hook.undo_armed = true;
                    }
                    Action::PassBoundary(b) => match b {
                        Boundary::Key(r) => self.field.push(key_char(r)),
                        Boundary::Text(c) => self.field.push(*c),
                    },
                    Action::Undo { backspaces, insert, .. } => {
                        for _ in 0..*backspaces {
                            self.field.pop();
                        }
                        self.field.push_str(insert);
                    }
                    Action::PassBackspace(_) => {
                        self.field.pop();
                    }
                    Action::Retype { backspaces, insert } => {
                        // (the swallowed key never reached the field; one that passed did)
                        for _ in 0..*backspaces {
                            self.field.pop();
                        }
                        self.field.push_str(insert);
                    }
                    Action::ReadAhead { .. } | Action::Learn(_) => {}
                }
            }
            // (the read-ahead comes back later, as a sentence fix does)
            let mut more = vec![];
            for a in &out {
                if let Action::ReadAhead { epoch, at, old, new } = a
                    && let Some(edit) = self.m.sentence_fix(*epoch, *at, old, new, vec![(old.clone(), new.clone())], self.t, &mut more)
                {
                    for _ in 0..edit.backspaces {
                        self.field.pop();
                    }
                    self.field.push_str(&edit.insert);
                }
            }
            out.extend(more);
            self.actions.extend(out);
        }

        fn type_str(&mut self, s: &str) {
            for c in s.chars() {
                match c {
                    '\n' => self.feed(KeyKind::Enter),
                    '\u{8}' => self.feed(KeyKind::Backspace),
                    _ => self.feed(KeyKind::Text(c.to_string())),
                }
            }
        }

        fn learns(&self) -> Vec<Learn> {
            self.actions.iter().filter_map(|a| if let Action::Learn(l) = a { Some(l.clone()) } else { None }).collect()
        }

        fn corrections(&self) -> usize {
            self.actions.iter().filter(|a| matches!(a, Action::Correct { .. })).count()
        }

        /// What the engine thread does with a sentence fix of `from` -> `to` (the first `from`
        /// in the snapshot taken now), applied after `between` was typed.
        fn sentence(&mut self, from: &str, to: &str, between: &str) -> Option<SentenceEdit> {
            let snap = self.m.snap();
            let byte = snap.text.find(from).unwrap();
            let at = snap.abs0 + snap.text[..byte].chars().count();
            let old = snap.text[byte..].to_string();
            let new = format!("{to}{}", &old[from.len()..]);
            self.type_str(between);
            let mut out = vec![];
            let edit = self.m.sentence_fix(snap.epoch, at, &old, &new, vec![(from.into(), to.into())], self.t, &mut out)?;
            for _ in 0..edit.backspaces {
                self.field.pop();
            }
            self.field.push_str(&edit.insert);
            self.hook.undo_armed = edit.undo;
            self.actions.extend(out);
            Some(edit)
        }
    }

    #[test]
    fn a_typo_is_corrected_at_the_space_with_only_the_differing_tail() {
        let mut d = Drive::new();
        d.type_str("teh ");
        assert_eq!(d.field, "the ");
        let c = d.actions.iter().find(|a| matches!(a, Action::Correct { .. })).unwrap();
        match c {
            Action::Correct { backspaces, insert, boundary, typed, corrected, .. } => {
                assert_eq!(*backspaces, 2, "t stays, eh goes");
                assert_eq!(insert, "he");
                assert!(matches!(boundary, Boundary::Key(_)), "the space is replayed as the real key");
                assert_eq!(typed, "teh");
                assert_eq!(corrected, "the");
            }
            _ => unreachable!(),
        }
        assert_eq!(d.m.text(), "the ");
    }

    #[test]
    fn a_word_in_doubt_is_settled_by_the_next_word() {
        let mut d = Drive::new();
        d.feed(KeyKind::Mouse);
        d.type_str("htis morning was");
        assert_eq!(d.field, "this morning was", "fixed once `morning` is done, the rest retyped");
        assert_eq!(d.m.text(), "this morning was");
        let mut d = Drive::new();
        d.feed(KeyKind::Mouse);
        d.type_str("htis posting ");
        assert_eq!(d.field, "htis posting ", "nothing settles it: left");
        let mut d = Drive::new();
        d.feed(KeyKind::Mouse);
        d.type_str("pools ofr kids ");
        assert_eq!(d.field, "pools for kids ", "a correction switched by the word after");
        let mut d = Drive::new();
        d.feed(KeyKind::Mouse);
        d.type_str("pools ofr zzz ");
        assert_eq!(d.field, "pools of zzz ", "never back to what was typed");
    }

    #[test]
    fn a_word_left_alone_is_learned_as_typed_with_its_stats() {
        let mut d = Drive::new();
        // (after a click the sentence start is unknown: no capital for the fake to add)
        d.feed(KeyKind::Mouse);
        d.type_str("cat ");
        assert_eq!(d.field, "cat ");
        assert_eq!(d.corrections(), 0);
        assert_eq!(d.learns(), vec![Learn::WordTyped { word: "cat".into(), stats: TypingStats { backspaces: 0, max_pause_ms: 100 } }]);
    }

    #[test]
    fn the_hook_swallows_only_the_boundary_right_after_the_armed_letter() {
        let st = HookState { armed_seq: 5, last_char_seq: 5, undo_armed: false, holding: false };
        assert_eq!(hook_verdict(&st, true, false, false, false), HookVerdict::SwallowBoundary);
        let late = HookState { armed_seq: 5, last_char_seq: 6, ..st };
        assert_eq!(hook_verdict(&late, true, false, false, false), HookVerdict::Pass, "a key came between: the engine fell behind");
        assert_eq!(hook_verdict(&st, false, false, false, false), HookVerdict::Pass, "a letter is never swallowed");
        let none = HookState { armed_seq: u64::MAX, last_char_seq: u64::MAX, ..st };
        assert_eq!(hook_verdict(&none, true, false, false, false), HookVerdict::Pass);
        assert_eq!(hook_verdict(&st, true, false, true, false), HookVerdict::Shortcut, "Ctrl+Space is a shortcut");
        let undo = HookState { undo_armed: true, ..none };
        assert_eq!(hook_verdict(&undo, false, true, false, false), HookVerdict::SwallowUndo);
        assert_eq!(hook_verdict(&none, false, true, false, false), HookVerdict::Pass, "a plain Backspace");
        let holding = HookState { holding: true, ..st };
        assert_eq!(hook_verdict(&holding, false, false, false, false), HookVerdict::Hold);
        let replaying = HookState { holding: true, ..none };
        assert_eq!(hook_verdict(&replaying, true, false, false, true), HookVerdict::Pass, "a replayed key is never held again");
    }

    #[test]
    fn a_boundary_the_hook_did_not_swallow_corrects_nothing() {
        let mut d = Drive::new();
        d.type_str("teh");
        // the engine fell behind: pretend the hook saw another key
        d.hook.last_char_seq += 1;
        d.feed(KeyKind::Text(" ".into()));
        assert_eq!(d.field, "teh ");
        assert_eq!(d.corrections(), 0);
        assert!(matches!(d.learns()[0], Learn::WordTyped { .. }));
    }

    #[test]
    fn punctuation_is_typed_as_text_and_enter_is_replayed_as_the_key() {
        let mut d = Drive::new();
        d.type_str("teh.");
        assert_eq!(d.field, "the.");
        match d.actions.iter().find(|a| matches!(a, Action::Correct { .. })).unwrap() {
            Action::Correct { insert, boundary, .. } => {
                assert_eq!(insert, "he.");
                assert_eq!(*boundary, Boundary::Text('.'));
            }
            _ => unreachable!(),
        }
        let mut d = Drive::new();
        d.type_str("teh\n");
        assert_eq!(d.field, "the\n");
        match d.actions.iter().find(|a| matches!(a, Action::Correct { .. })).unwrap() {
            Action::Correct { insert, boundary, .. } => {
                assert_eq!(insert, "he");
                assert!(matches!(boundary, Boundary::Key(_)));
            }
            _ => unreachable!(),
        }
        // no undo after Enter: the line may be gone
        d.feed(KeyKind::Backspace);
        assert!(d.actions.iter().all(|a| !matches!(a, Action::Undo { .. })));
        assert_eq!(d.field, "the");
    }

    #[test]
    fn backspace_right_after_a_correction_restores_what_was_typed() {
        let mut d = Drive::new();
        d.type_str("teh ");
        assert_eq!(d.field, "the ");
        d.feed(KeyKind::Backspace);
        assert_eq!(d.field, "teh ", "the typed word and the space come back");
        assert_eq!(d.m.text(), "teh ");
        match d.actions.iter().find(|a| matches!(a, Action::Undo { .. })).unwrap() {
            Action::Undo { backspaces, insert, .. } => {
                assert_eq!(*backspaces, 3, "he + space");
                assert_eq!(insert, "eh ");
            }
            _ => unreachable!(),
        }
        // the change stops now; "keep as typed" only once the word is kept
        assert_eq!(d.learns(), vec![Learn::Reject { typed: "teh".into(), corrected: "the".into() }]);
        // an undo is not undoable
        d.feed(KeyKind::Backspace);
        assert_eq!(d.field, "teh");
        assert_eq!(d.actions.iter().filter(|a| matches!(a, Action::Undo { .. })).count(), 1);
        // (deleting the space is not editing the word) the next word keeps it: a revert
        d.type_str(" x");
        assert!(d.learns().contains(&Learn::Revert { typed: "teh".into(), corrected: "the".into() }));
    }

    #[test]
    fn backspace_after_five_seconds_is_a_plain_backspace() {
        let mut d = Drive::new();
        d.type_str("teh ");
        d.t += UNDO_WINDOW_MS;
        d.feed(KeyKind::Backspace);
        assert_eq!(d.field, "the");
        assert!(d.actions.iter().any(|a| matches!(a, Action::PassBackspace(_))));
        assert!(d.learns().iter().all(|l| !matches!(l, Learn::Revert { .. })));
    }

    #[test]
    fn the_next_word_accepts_the_correction_once() {
        let mut d = Drive::new();
        d.type_str("teh cat ");
        let accepts: Vec<_> = d.learns().into_iter().filter(|l| matches!(l, Learn::Correction { .. })).collect();
        assert_eq!(accepts, vec![Learn::Correction { typed: "teh".into(), corrected: "the".into() }]);
        // and Backspace is no longer an undo
        d.feed(KeyKind::Backspace);
        assert_eq!(d.field, "the cat");
    }

    #[test]
    fn retyping_the_original_at_the_same_spot_is_a_revert() {
        let mut d = Drive::new();
        d.type_str("teh x");
        assert_eq!(d.field, "the x");
        // delete back through the correction (not the very next key: plain backspaces)
        d.type_str("\u{8}\u{8}\u{8}\u{8}\u{8}");
        assert_eq!(d.field, "");
        d.type_str("teh ");
        assert_eq!(d.field, "teh ", "the retyped original stays");
        assert!(d.learns().contains(&Learn::Revert { typed: "teh".into(), corrected: "the".into() }));
        // the next time the engine arms again (a fresh table knows nothing of the revert); fine
    }

    #[test]
    fn shortcuts_navigation_and_clicks_reset_the_word() {
        for kind in [KeyKind::Shortcut, KeyKind::Nav, KeyKind::Mouse, KeyKind::Reset] {
            let mut d = Drive::new();
            d.type_str("teh");
            d.feed(kind.clone());
            d.feed(KeyKind::Text(" ".into()));
            assert_eq!(d.corrections(), 0, "{kind:?}");
            assert_eq!(d.field, "teh ", "{kind:?}");
            assert_eq!(d.m.text(), " ", "{kind:?}: the model forgot the field");
        }
    }

    #[test]
    fn after_a_reset_the_sentence_start_is_unknown_so_nothing_is_capitalised() {
        let mut d = Drive::new();
        d.type_str("hello ");
        assert_eq!(d.field, "Hello ", "an empty field starts a sentence");
        d.feed(KeyKind::Mouse);
        d.type_str("hello ");
        assert_eq!(d.field, "Hello hello ", "after a click we do not know where we are");
        d.type_str("one. two ");
        assert_eq!(d.field, "Hello hello one. Two ");
    }

    #[test]
    fn a_dead_key_disarms_without_a_boundary() {
        let mut d = Drive::new();
        d.type_str("teh");
        d.feed(KeyKind::Text(String::new()));
        assert_eq!(d.hook.armed_seq, u64::MAX);
        d.feed(KeyKind::Text(" ".into()));
        assert_eq!(d.corrections(), 0);
    }

    #[test]
    fn deleting_a_letter_and_ending_the_word_still_corrects_it() {
        let mut d = Drive::new();
        d.type_str("tehx\u{8} ");
        assert_eq!(d.field, "the ");
        let stats = d.learns().iter().find_map(|l| if let Learn::WordTyped { .. } = l { Some(()) } else { None });
        assert!(stats.is_none(), "a corrected word is not learned as typed");
    }

    #[test]
    fn typing_stats_count_backspaces_and_the_longest_pause() {
        let mut d = Drive::new();
        d.feed(KeyKind::Mouse);
        d.type_str("ca");
        d.t += 2000;
        d.type_str("ts\u{8} ");
        match &d.learns()[0] {
            Learn::WordTyped { word, stats } => {
                assert_eq!(word, "cat");
                assert_eq!(stats.backspaces, 1);
                assert_eq!(stats.max_pause_ms, 2100);
                assert!(!stats.confident());
            }
            l => panic!("{l:?}"),
        }
    }

    #[test]
    fn incognito_corrects_but_learns_nothing() {
        let mut d = Drive::new();
        d.m.set_incognito(true);
        d.type_str("teh cat ");
        assert_eq!(d.field, "the cat ");
        assert!(d.learns().is_empty());
        d.feed(KeyKind::Backspace);
        assert!(d.learns().is_empty());
    }

    #[test]
    fn the_filter_switches_kinds_off() {
        let mut d = Drive::new();
        d.m.set_filter(Filter { capitals: false, ..Filter::default() });
        d.type_str("hello teh ios ");
        assert_eq!(d.field, "hello the ios ");
        let mut d = Drive::new();
        d.m.set_filter(Filter { typos: false, ..Filter::default() });
        d.type_str("hello teh ");
        assert_eq!(d.field, "Hello teh ");
        let mut d = Drive::new();
        d.m.set_filter(Filter { sentence_capitals: false, ..Filter::default() });
        d.type_str("hello ios ");
        assert_eq!(d.field, "hello iOS ");
    }

    #[test]
    fn the_before_text_is_capped_and_positions_survive_the_trim() {
        let mut d = Drive::new();
        for _ in 0..120 {
            d.type_str("word word ");
        }
        assert_eq!(d.m.text().chars().count(), BEFORE_CAP);
        d.type_str("teh x\u{8}\u{8}\u{8}\u{8}\u{8}teh ");
        assert!(d.learns().contains(&Learn::Revert { typed: "teh".into(), corrected: "the".into() }));
    }

    #[test]
    fn in_a_chat_field_enter_empties_the_box() {
        let mut d = Drive::new();
        let mut out = vec![];
        d.m.focus(Field { kind: FieldKind::Chat, ..Field::default() }, Some(true), &mut out);
        d.type_str("hello\nthere ");
        assert_eq!(d.field, "Hello\nThere ");
        assert_eq!(d.m.text(), "There ", "the sent line is gone from the model");
        // the WoW link's length check: known after Enter emptied the box, unknown after a reset
        assert_eq!(d.m.field_len(), Some(6));
        d.type_str("teh");
        assert_eq!(d.m.field_len(), Some(9), "the word counts");
        d.feed(KeyKind::Mouse);
        assert_eq!(d.m.field_len(), None, "a click: the text before the caret is unknown");
        d.type_str("x");
        assert_eq!(d.m.field_len(), None);
    }

    #[test]
    fn a_swallowed_boundary_with_nothing_to_correct_passes() {
        let mut d = Drive::new();
        d.type_str("teh");
        // the engine thread skipped the correction because the field changed: the machine is told
        d.hook.armed_seq = d.seq; // (the hook will swallow)
        d.feed(KeyKind::Text(" ".into()));
        assert_eq!(d.field, "the ");
        d.m.correction_skipped("teh", "the");
        assert_eq!(d.m.text(), "teh ");
    }

    #[test]
    fn word_and_boundary_characters_are_what_the_engine_expects() {
        for c in ['a', 'é', '9', '\'', '’', '-', '_', '@', '/'] {
            assert!(is_word_char(c), "{c}");
        }
        for c in [' ', '\n', '.', ',', ';', ':', '!', '?', ')', '"', '»'] {
            assert!(!is_word_char(c) && is_boundary_char(c), "{c}");
        }
        assert!(!is_boundary_char('('), "an opener ends a word but is not worth a correction");
        assert_eq!(common_prefix("teh", "the"), 1);
        assert_eq!(common_prefix("école", "ecole"), 0);
        assert_eq!(common_prefix("ecole", "école"), 0);
    }
    #[test]
    fn a_sentence_fix_changes_an_earlier_word_and_keeps_what_follows() {
        let mut d = Drive::new();
        d.type_str("it start to work ");
        let e = d.sentence("start", "starts", "").unwrap();
        // only the differing tail goes out: "start" stays, "s to work " is retyped
        assert_eq!(e.backspaces, " to work ".len());
        assert_eq!(e.insert, "s to work ");
        assert_eq!(d.field, "it starts to work ");
        assert!(e.undo);
        d.type_str("now ");
        assert_eq!(d.field, "it starts to work now ");
        assert_eq!(d.m.text(), d.field);
        // nothing is learned from it
        assert!(!d.learns().iter().any(|l| matches!(l, Learn::Correction { typed, .. } if typed.contains("start"))));
    }

    #[test]
    fn a_sentence_fix_retypes_the_word_in_progress() {
        let mut d = Drive::new();
        d.type_str("it start to work ");
        let e = d.sentence("start", "starts", "no").unwrap();
        assert!(!e.undo);
        assert_eq!(d.field, "it starts to work no");
        d.type_str("w ");
        assert_eq!(d.field, "it starts to work now ");
        assert_eq!(d.m.text(), d.field);
    }

    #[test]
    fn backspace_right_after_a_sentence_fix_puts_the_words_back() {
        let mut d = Drive::new();
        d.type_str("it start to work ");
        d.sentence("start", "starts", "").unwrap();
        d.type_str("\u{8}");
        assert_eq!(d.field, "it start to work ");
        assert_eq!(d.m.text(), d.field);
        assert!(d.learns().contains(&Learn::SentenceRevert(vec![("start".into(), "starts".into())])));
    }

    #[test]
    fn a_sentence_fix_is_dropped_when_the_text_moved_on() {
        let mut d = Drive::new();
        d.type_str("it start to work ");
        // the user deleted back into what was read
        assert!(d.sentence("start", "starts", "\u{8}\u{8}").is_none());
        assert_eq!(d.field, "it start to wor");
        // the caret moved: the field model started over
        let mut d = Drive::new();
        d.type_str("it start to work ");
        let snap = d.m.snap();
        d.feed(KeyKind::Nav);
        let mut out = vec![];
        assert!(d.m.sentence_fix(snap.epoch, snap.abs0 + 3, "start to work ", "starts to work ", vec![], 0, &mut out).is_none());
    }
    #[test]
    fn an_undone_correction_whose_word_is_then_edited_is_no_revert() {
        let mut d = Drive::new();
        d.type_str("teh ");
        d.feed(KeyKind::Backspace);
        assert_eq!(d.field, "teh ");
        // into the word: " " then "h", then a different ending
        d.type_str("\u{8}\u{8}a now ");
        // (the test table gives the sentence capital)
        assert_eq!(d.field, "Tea now ");
        let learns = d.learns();
        assert!(!learns.iter().any(|l| matches!(l, Learn::Revert { .. })), "{learns:?}");
        assert!(learns.contains(&Learn::SelfCorrection { typed: "teh".into(), intended: "tea".into() }));
        // the whole word deleted and written again from its start: the same
        let mut d = Drive::new();
        d.type_str("teh ");
        d.feed(KeyKind::Backspace);
        d.type_str("\u{8}\u{8}\u{8}\u{8}ten ");
        assert_eq!(d.field.to_lowercase(), "ten ");
        assert!(!d.learns().iter().any(|l| matches!(l, Learn::Revert { .. })));
        assert!(d.learns().contains(&Learn::SelfCorrection { typed: "teh".into(), intended: "ten".into() }));
        // a click away after the undo: nothing is learned beyond the session stop
        let mut d = Drive::new();
        d.type_str("teh ");
        d.feed(KeyKind::Backspace);
        d.feed(KeyKind::Mouse);
        d.type_str("more ");
        assert!(!d.learns().iter().any(|l| matches!(l, Learn::Revert { .. } | Learn::SelfCorrection { .. })));
    }
    fn phrases(d: &Drive) -> Vec<(String, bool)> {
        d.learns().into_iter().filter_map(|l| match l {
            Learn::Phrase { text, start, .. } => Some((text, start)),
            _ => None,
        }).collect()
    }

    #[test]
    fn a_sentence_is_learned_once_the_next_one_starts() {
        let mut d = Drive::new();
        d.type_str("we went to school. ");
        assert!(phrases(&d).is_empty(), "not yet: the period can still be undone");
        d.type_str("then");
        assert_eq!(phrases(&d).into_iter().map(|(t, s)| (t.to_lowercase(), s)).collect::<Vec<_>>(), vec![("we went to school.".to_string(), true)]);
        // a Backspace over the period: nothing is learned at that point
        let mut d = Drive::new();
        d.type_str("we went to school.\u{8}\u{8} now");
        assert!(phrases(&d).is_empty());
    }

    #[test]
    fn a_field_left_or_a_chat_line_sent_is_learned_and_incognito_learns_nothing() {
        let mut d = Drive::new();
        d.type_str("see you soon ");
        let mut out = vec![];
        d.m.focus(Field::default(), Some(true), &mut out);
        assert!(out.iter().any(|a| matches!(a, Action::Learn(Learn::Phrase { text, start: true, .. }) if text.to_lowercase() == "see you soon ")));
        // a click mid-sentence: the caret may go back to fix it, nothing is learned
        let mut d = Drive::new();
        d.type_str("see you soon ");
        d.feed(KeyKind::Mouse);
        assert!(phrases(&d).is_empty());
        // a chat line
        let mut d = Drive::new();
        d.m.field.kind = FieldKind::Chat;
        d.type_str("see you soon\n");
        assert_eq!(phrases(&d).into_iter().map(|(t, s)| (t.to_lowercase(), s)).collect::<Vec<_>>(), vec![("see you soon".to_string(), true)]);
        // incognito, a code field: nothing
        let mut d = Drive::new();
        d.m.set_incognito(true);
        d.type_str("we went to school. then");
        assert!(phrases(&d).is_empty());
        let mut d = Drive::new();
        d.m.field.kind = FieldKind::Code;
        d.type_str("we went to school. then");
        assert!(phrases(&d).is_empty());
    }

    #[test]
    fn a_suggestion_taken_completes_the_word_and_the_model_follows() {
        let mut d = Drive::new();
        d.type_str("we went to sc");
        assert_eq!(d.m.suggest_context(), ("we went to ".to_string(), "sc".to_string()));
        let mut out = vec![];
        let (bs, ins) = d.m.accept_suggestion("school", false, &mut out).unwrap();
        assert_eq!((bs, ins.as_str()), (0, "hool "));
        assert_eq!(d.m.text(), "we went to school ");
        // a casing change retypes the letters that differ
        let mut d = Drive::new();
        d.type_str("we met in pa");
        let (bs, ins) = d.m.accept_suggestion("Paris", false, &mut out).unwrap();
        assert_eq!((bs, ins.as_str()), (2, "Paris "));
        // the next word, only right after a space
        let mut d = Drive::new();
        d.type_str("we went ");
        assert_eq!(d.m.accept_suggestion("to", false, &mut out), Some((0, "to ".to_string())));
        assert_eq!(d.m.text(), "we went to ");
        let mut d = Drive::new();
        d.type_str("we went,");
        assert_eq!(d.m.accept_suggestion("to", false, &mut out), None);
        // a word that no longer fits
        let mut d = Drive::new();
        d.type_str("we went to sx");
        assert_eq!(d.m.accept_suggestion("school", false, &mut out), None);
    }
    /// Take a suggestion as the app would: the machine, then the field gets the insert.
    fn take(d: &mut Drive, word: &str, french: bool) {
        let mut out = vec![];
        let (bs, ins) = d.m.accept_suggestion(word, french, &mut out).unwrap();
        for _ in 0..bs {
            d.field.pop();
        }
        d.field.push_str(&ins);
        // (the take arms the hook for the next boundary key)
        d.seq += 1;
        d.hook.last_char_seq = d.seq;
        d.hook.armed_seq = d.seq;
    }

    #[test]
    fn punctuation_after_a_taken_suggestion_replaces_its_space() {
        let mut d = Drive::new();
        d.type_str("we went to sc");
        take(&mut d, "school", false);
        assert_eq!(d.field, "we went to school ");
        d.type_str(". then");
        assert_eq!(d.field, "we went to school. then");
        assert_eq!(d.m.text(), d.field);
        // a space or a letter: nothing special
        let mut d = Drive::new();
        d.type_str("we went to sc");
        take(&mut d, "school", false);
        d.type_str("now");
        assert_eq!(d.field, "we went to school now");
        // French keeps its space before ; : ! ?, not before . or ,
        let mut d = Drive::new();
        d.type_str("je vais à la pl");
        take(&mut d, "plage", true);
        d.type_str("!");
        assert_eq!(d.field, "je vais à la plage !");
        let mut d = Drive::new();
        d.type_str("je vais à la pl");
        take(&mut d, "plage", true);
        d.type_str(",");
        assert_eq!(d.field, "je vais à la plage,");
        // English: ? goes against the word
        let mut d = Drive::new();
        d.type_str("so is it sc");
        take(&mut d, "school", false);
        d.type_str("?");
        assert_eq!(d.field, "so is it school?");
    }

    #[test]
    fn shift_enter_in_chat_keeps_context_and_dirty_from_tracks_backspace() {
        let mut d = Drive::new();
        d.m.focus(Field { kind: FieldKind::Chat, ..Default::default() }, Some(true), &mut vec![]);
        let e0 = d.m.snap().epoch;
        d.type_str("hello ");
        let mut out = vec![];
        let mut k = KeyIn::new(99, 100, KeyKind::Enter);
        k.shift = true;
        d.m.key(k, &d.d, &mut out);
        assert_eq!(d.m.snap().epoch, e0, "Shift+Enter must not clear chat context");
        assert_eq!(d.m.text(), "Hello \n");

        // Backspace updates dirty_from for the second look
        let _ = d.m.take_snap();
        let bs = KeyIn::new(100, 110, KeyKind::Backspace);
        d.m.key(bs, &d.d, &mut out);
        let snap = d.m.take_snap();
        assert!(snap.dirty_from < 7, "dirty_from should rewind on Backspace: {}", snap.dirty_from);

        // sentence_fix refuses edits spanning newlines
        assert!(d.m.sentence_fix(e0, 0, "hello \n", "Hello \n", vec![], 120, &mut out).is_none());
    }

    #[test]
    fn accept_suggestion_handles_multi_word_continuations() {
        let mut d = Drive::new();
        d.type_str("please ");
        let w0 = d.m.words_ended();
        take(&mut d, "let me", false);
        assert_eq!(d.field, "Please let me ");
        assert_eq!(d.m.words_ended(), w0 + 2);
    }

    #[test]
    fn a_space_typed_before_closing_punctuation_goes_in_english() {
        for (typed, field) in [
            ("is it ok ?", "is it ok?"),
            ("Wait .", "Wait."),
            ("One , two", "One, two"),
            ("Note : this", "Note: this"),
            ("Wow ?!", "Wow?!"),
            ("Really !", "Really!"),
            ("Wait ...", "Wait..."),
        ] {
            let mut d = Drive::new();
            d.type_str(typed);
            assert_eq!(d.field, field, "{typed}");
            assert_eq!(d.m.text(), field, "the model follows: {typed}");
        }
    }

    #[test]
    fn the_space_comes_back_when_the_mark_opened_something() {
        for typed in ["Nice :)", "ok ;-)", "Use .NET", "Costs .5", "See :D", "at :30"] {
            let mut d = Drive::new();
            d.type_str(typed);
            assert_eq!(d.field, typed);
            assert_eq!(d.m.text(), typed, "the model follows: {typed}");
        }
    }

    #[test]
    fn french_keeps_its_space_before_high_punctuation_but_not_before_a_period() {
        for (typed, field) in [("Bonjour ?", "Bonjour ?"), ("Bonjour !", "Bonjour !"), ("Bonjour : oui", "Bonjour : oui"), ("Bonjour .", "Bonjour.")] {
            let mut d = Drive::new();
            d.type_str(typed);
            assert_eq!(d.field, field, "{typed}");
        }
        // after a space at the start of a line, or after another mark, nothing moves
        let mut d = Drive::new();
        d.type_str("ok) ?");
        assert_eq!(d.field, "ok) ?");
    }
}
