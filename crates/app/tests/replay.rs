//! Headless replay of the whole keystroke path: a fake hook (the pure `hook_verdict` with the
//! hook's own bookkeeping), the dead-key composer over a US-International table, the
//! `typing::Machine`, the real `Engine` loaded from `data/build/bin`, and a fake injector that
//! applies the machine's actions to a `String` with a caret. Sentences with typos, dead-key
//! accents in both kernel orders, Backspace undo, retype reverts (twice = permanent), keys held
//! during a correction, shortcuts and navigation, Enter as a boundary.
//! Nothing here touches Windows. Skips with a message when the engine data is missing.

use std::path::PathBuf;

use engine::{Engine, FieldKind, Params, RevertOutcome, TypedOutcome};
use winautocorrect::compose::{Composer, DeadKeys};
use winautocorrect::typing::{Action, Boundary, Field, HookState, HookVerdict, KeyIn, KeyKind, Learn, Machine, RawKey, hook_verdict, is_boundary_char};

const VK_SPACE: u32 = 0x20;
const VK_RETURN: u32 = 0x0D;
const VK_BACK: u32 = 0x08;
const VK_LEFT: u32 = 0x25;

fn engine() -> Option<Engine> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("data").join("build").join("bin");
    if !dir.join("lexicon.fst").is_file() {
        eprintln!("replay test skipped: no engine data in {} (run build-data first)", dir.display());
        return None;
    }
    let data = engine::DataSet::load(&dir).expect("engine data");
    let mut e = Engine::new(data, Params::default());
    e.on_session_start();
    Some(e)
}

/// One key press as the user makes it.
#[derive(Clone, Debug)]
enum Tap {
    /// A plain key that types this character (Shift included).
    Key(char),
    /// A dead key (its spacing character).
    Dead(char),
    /// A dead key then a base key in one burst: the hook sees the raw base key before the app
    /// has processed the dead key (the composer must compose from the table).
    DeadBurst(char, char),
    Enter,
    Backspace,
    Left,
    /// Ctrl + letter.
    Ctrl(char),
    Click,
    /// Move the clock.
    Wait(u64),
    /// Keys that arrive while the next correction's SendInput is in flight (held, replayed).
    During(Vec<Tap>),
}

fn taps(s: &str) -> Vec<Tap> {
    s.chars()
        .map(|c| match c {
            '\n' => Tap::Enter,
            '\u{8}' => Tap::Backspace,
            c => Tap::Key(c),
        })
        .collect()
}

struct Sim {
    engine: Engine,
    machine: Machine,
    composer: Composer,
    table: DeadKeys,
    hook: HookState,
    undo_at: u64,
    seq: u64,
    t: u64,
    /// The app's text and caret.
    field: Vec<char>,
    caret: usize,
    /// The kernel's dead-key state as the app left it (shared with the hook).
    app_dead: Option<char>,
    during: Vec<Tap>,
    corrections: Vec<(String, String)>,
    undos: usize,
    reverts: Vec<RevertOutcome>,
    typed_outcomes: Vec<TypedOutcome>,
}

impl Sim {
    fn new(engine: Engine, kind: FieldKind) -> Sim {
        let mut machine = Machine::new();
        let mut out = vec![];
        machine.focus(Field { kind, ..Field::default() }, Some(true), &mut out);
        Sim {
            engine,
            machine,
            composer: Composer::default(),
            table: DeadKeys::us_international(),
            hook: HookState { armed_seq: u64::MAX, ..Default::default() },
            undo_at: 0,
            seq: 0,
            t: 0,
            field: vec![],
            caret: 0,
            app_dead: None,
            during: vec![],
            corrections: vec![],
            undos: 0,
            reverts: vec![],
            typed_outcomes: vec![],
        }
    }

    fn text(&self) -> String {
        self.field.iter().collect()
    }

    fn new_session(&mut self) {
        self.engine.on_session_start();
        let mut out = vec![];
        self.machine.focus(Field::default(), Some(true), &mut out);
        self.field.clear();
        self.caret = 0;
        self.composer.reset();
        self.app_dead = None;
    }

    // --- the app (the kernel's dead-key state is the app's) ---------------------------------

    fn app_insert(&mut self, s: &str) {
        for c in s.chars() {
            self.field.insert(self.caret, c);
            self.caret += 1;
        }
    }

    fn app_backspace(&mut self) {
        if self.caret > 0 {
            self.caret -= 1;
            self.field.remove(self.caret);
        }
    }

    /// The app receives a real key with character `c` (after Windows' own composition).
    fn app_key(&mut self, c: char) {
        match self.app_dead.take() {
            None => self.app_insert(&c.to_string()),
            Some(d) => {
                if c == ' ' {
                    self.app_insert(&d.to_string());
                } else if let Some(&x) = self.table.compose.get(&(d, c)) {
                    self.app_insert(&x.to_string());
                } else {
                    self.app_insert(&format!("{d}{c}"));
                }
            }
        }
    }

    /// What `ToUnicodeEx(0x4)` returns in the hook for a plain key, given the app's state.
    fn decode(&self, c: char, app_first: bool) -> (i32, [u16; 4]) {
        let mut buf = [0u16; 4];
        match self.app_dead {
            Some(d) if app_first => {
                if c == ' ' {
                    buf[0] = d as u16;
                    (1, buf)
                } else if let Some(&x) = self.table.compose.get(&(d, c)) {
                    buf[0] = x as u16;
                    (1, buf)
                } else {
                    buf[0] = d as u16;
                    buf[1] = c as u16;
                    (2, buf)
                }
            }
            _ => {
                buf[0] = c as u16;
                (1, buf)
            }
        }
    }

    // --- the hook ----------------------------------------------------------------------------

    /// One real key-down through the hook model; returns (swallowed, kind, decoded text).
    fn hook(&mut self, vk: u32, ret: i32, chars: [u16; 4], shortcut: bool, replay: bool) -> (bool, HookVerdict) {
        self.seq += 1;
        if shortcut {
            self.hook.armed_seq = u64::MAX;
            self.hook.undo_armed = false;
            return (false, HookVerdict::Shortcut);
        }
        let boundary = vk == VK_RETURN || (ret == 1 && char::from_u32(chars[0] as u32).is_some_and(is_boundary_char));
        let undo_armed = std::mem::take(&mut self.hook.undo_armed) && self.t.saturating_sub(self.undo_at) <= 5000;
        let st = HookState { undo_armed, holding: false, ..self.hook };
        let v = hook_verdict(&st, boundary, vk == VK_BACK, false, replay);
        match v {
            HookVerdict::SwallowBoundary => {
                self.hook.armed_seq = u64::MAX;
                (true, v)
            }
            HookVerdict::SwallowUndo => (true, v),
            _ => {
                self.hook.armed_seq = u64::MAX;
                if ret != 0 {
                    self.hook.last_char_seq = self.seq;
                }
                (false, v)
            }
        }
    }

    // --- one tap through everything ---------------------------------------------------------

    fn tap(&mut self, tap: Tap, replay: bool) {
        self.t += 80;
        match tap {
            Tap::Wait(ms) => self.t += ms,
            Tap::During(v) => self.during = v,
            Tap::Click => {
                self.caret = self.field.len();
                self.machine_key(KeyKind::Mouse, false, RawKey::default());
            }
            Tap::Ctrl(c) => {
                let (_, _) = self.hook(c as u32, 0, [0; 4], true, replay);
                // (Ctrl+A selects all in the app; the sim just resets like the machine does)
                self.machine_key(KeyKind::Shortcut, false, RawKey::default());
            }
            Tap::Left => {
                let (_, _) = self.hook(VK_LEFT, 0, [0; 4], false, replay);
                self.caret = self.caret.saturating_sub(1);
                self.machine_key(KeyKind::Nav, false, RawKey { vk: VK_LEFT, scan: 0x4B, extended: true });
            }
            Tap::Enter => {
                let mut chars = [0u16; 4];
                chars[0] = b'\r' as u16;
                let (swallowed, _) = self.hook(VK_RETURN, 1, chars, false, replay);
                if !swallowed {
                    self.app_dead = None;
                    self.app_insert("\n");
                }
                let _ = self.composer.feed(&self.table, 1, &chars, false);
                self.machine_key(KeyKind::Enter, swallowed, RawKey { vk: VK_RETURN, scan: 0x1C, extended: false });
            }
            Tap::Backspace => {
                let mut chars = [0u16; 4];
                chars[0] = 8;
                let (swallowed, _) = self.hook(VK_BACK, 1, chars, false, replay);
                if !swallowed {
                    self.app_backspace();
                }
                self.machine_key(KeyKind::Backspace, swallowed, RawKey { vk: VK_BACK, scan: 0x0E, extended: false });
            }
            Tap::Dead(d) => {
                let mut chars = [0u16; 4];
                chars[0] = d as u16;
                let (_, _) = self.hook(0xDE, -1, chars, false, replay);
                // the app: a second dead key emits both and clears
                match self.app_dead.take() {
                    Some(p) => self.app_insert(&format!("{p}{d}")),
                    None => self.app_dead = Some(d),
                }
                let text = self.composer.feed(&self.table, -1, &chars, false);
                self.machine_key(KeyKind::Text(text), false, RawKey { vk: 0xDE, scan: 0x28, extended: false });
            }
            Tap::DeadBurst(d, c) => {
                self.tap(Tap::Dead(d), replay);
                self.key(c, false, replay);
            }
            Tap::Key(c) => self.key(c, true, replay),
        }
    }

    fn key(&mut self, c: char, app_first: bool, replay: bool) {
        let (ret, chars) = self.decode(c, app_first);
        let vk = if c == ' ' { VK_SPACE } else { c.to_ascii_uppercase() as u32 };
        let (swallowed, _) = self.hook(vk, ret, chars, false, replay);
        if !swallowed {
            self.app_key(c);
        }
        let text = self.composer.feed(&self.table, ret, &chars, c == ' ');
        self.machine_key(KeyKind::Text(text), swallowed, RawKey { vk, scan: 0x39, extended: false });
    }

    fn machine_key(&mut self, kind: KeyKind, swallowed: bool, raw: RawKey) {
        let k = KeyIn { seq: self.seq, t_ms: self.t, kind, swallowed, caps_lock: false, shift: false, raw };
        let mut out = vec![];
        self.machine.key(k, &self.engine, &mut out);
        self.act(out);
    }

    fn boundary_char(&self, b: &Boundary) -> char {
        match b {
            Boundary::Key(r) if r.vk == VK_RETURN => '\n',
            Boundary::Key(_) => ' ',
            Boundary::Text(c) => *c,
        }
    }

    fn act(&mut self, out: Vec<Action>) {
        for a in out {
            match a {
                Action::Arm(seq) => self.hook.armed_seq = seq,
                Action::Disarm => self.hook.armed_seq = u64::MAX,
                Action::Correct { backspaces, insert, boundary, typed, corrected, .. } => {
                    // one SendInput, applied by the app in order
                    for _ in 0..backspaces {
                        self.app_backspace();
                    }
                    self.app_insert(&insert);
                    if let Boundary::Key(_) = boundary {
                        let c = self.boundary_char(&boundary);
                        self.app_insert(&c.to_string());
                    }
                    self.corrections.push((typed, corrected));
                    // keys held meanwhile come back now, as replayed real keys
                    let during = std::mem::take(&mut self.during);
                    let held = !during.is_empty();
                    for t in during {
                        self.tap(t, true);
                    }
                    let undoable = !matches!(boundary, Boundary::Key(r) if r.vk == VK_RETURN);
                    self.hook.undo_armed = undoable && !held;
                    self.undo_at = self.t;
                }
                Action::PassBoundary(b) => {
                    let c = self.boundary_char(&b);
                    self.app_insert(&c.to_string());
                    self.hook.undo_armed = false;
                }
                Action::Undo { backspaces, insert, .. } => {
                    for _ in 0..backspaces {
                        self.app_backspace();
                    }
                    self.app_insert(&insert);
                    self.undos += 1;
                    self.hook.undo_armed = false;
                }
                Action::PassBackspace(_) => {
                    self.app_backspace();
                    self.hook.undo_armed = false;
                }
                Action::Retype { backspaces, insert } => {
                    for _ in 0..backspaces {
                        self.app_backspace();
                    }
                    self.app_insert(&insert);
                }
                // (the read-ahead, through the sentence fix like in the app)
                Action::ReadAhead { epoch, at, old, new } => {
                    let mut more = vec![];
                    if let Some(e) = self.machine.sentence_fix(epoch, at, &old, &new, vec![], self.t, &mut more) {
                        for _ in 0..e.backspaces {
                            self.app_backspace();
                        }
                        self.app_insert(&e.insert);
                        self.corrections.push((old, new));
                        self.hook.undo_armed = e.undo;
                    }
                    self.act(more);
                }
                Action::Learn(l) => match l {
                    Learn::Correction { typed, corrected } => self.engine.on_correction(&typed, &corrected),
                    Learn::Revert { typed, corrected } => {
                        let r = self.engine.on_revert(&typed, &corrected);
                        self.reverts.push(r);
                    }
                    Learn::WordTyped { word, stats } => {
                        let r = self.engine.on_word_typed(&word, Some(stats), Some("Replay"));
                        self.typed_outcomes.push(r);
                    }
                    // (the sentence model is not in the replay)
                    Learn::SentenceRevert(_) => {}
                    Learn::Reject { typed, corrected } => self.engine.on_reject(&typed, &corrected),
                    Learn::SelfCorrection { typed, intended } => self.engine.on_self_correction(&typed, &intended),
                    Learn::Phrase { text, start, app } => self.engine.learn_phrases(&text, start, app.as_deref()),
                },
            }
        }
    }

    fn run(&mut self, taps: &[Tap]) {
        for t in taps {
            self.tap(t.clone(), false);
        }
    }

    fn type_str(&mut self, s: &str) {
        self.run(&taps(s));
    }
}

macro_rules! sim {
    () => {
        match engine() {
            Some(e) => Sim::new(e, FieldKind::Text),
            None => return,
        }
    };
}

#[test]
fn typos_are_fixed_at_the_boundary_and_the_sentence_starts_with_a_capital() {
    let mut s = sim!();
    s.type_str("teh cat sat on teh mat. it was fine, teh end ");
    assert_eq!(s.text(), "The cat sat on the mat. It was fine, the end ");
    assert_eq!(s.corrections.len(), 4, "{:?}", s.corrections);
    assert!(s.corrections.contains(&("teh".into(), "The".into())));
    assert!(s.corrections.contains(&("it".into(), "It".into())));
    // the words left alone were reported with their stats
    assert!(s.typed_outcomes.len() >= 6);
}

#[test]
fn a_boundary_the_hook_did_not_swallow_leaves_the_word() {
    let mut s = sim!();
    s.type_str("teh");
    // the engine fell behind: another key was decoded after the arming letter
    s.hook.last_char_seq += 1;
    s.type_str(" ");
    assert_eq!(s.text(), "teh ");
    assert!(s.corrections.is_empty());
}

#[test]
fn dead_key_accents_type_cleanly_in_both_kernel_orders() {
    let mut s = sim!();
    // l'été as typed on US-International: l ' Space ' e t ' e
    s.run(&[Tap::Key('l'), Tap::Dead('\''), Tap::Key(' '), Tap::Dead('\''), Tap::Key('e'), Tap::Key('t'), Tap::Dead('\''), Tap::Key('e'), Tap::Key(' ')]);
    // (an elision opening the field takes the sentence capital: L'été)
    assert_eq!(s.text(), "L'été ", "the apostrophe and two accents, untouched");
    assert_eq!(s.machine.text(), "L'été ", "the model saw the same text as the app");
    // naïve in a burst (the hook sees the raw keys)
    s.run(&[Tap::Key('n'), Tap::Key('a'), Tap::DeadBurst('"', 'i'), Tap::Key('v'), Tap::Key('e'), Tap::Key(' ')]);
    assert_eq!(s.text(), "L'été naïve ");
    assert_eq!(s.machine.text(), "L'été naïve ");
    // ça va, with the cedilla from the layout's table, then a dead + dead pair
    s.run(&[Tap::Dead('\''), Tap::Key('c'), Tap::Key('a'), Tap::Key(' '), Tap::Key('v'), Tap::Key('a'), Tap::Dead('\''), Tap::Dead('^'), Tap::Key(' ')]);
    assert_eq!(s.text(), "L'été naïve ça va'^ ");
    assert_eq!(s.machine.text(), "L'été naïve ça va'^ ");
    assert!(s.corrections.iter().all(|(t, _)| t != "naïve" && t != "ça" && t != "été"), "{:?}", s.corrections);
}

#[test]
fn french_accents_are_repaired_in_a_french_sentence() {
    let mut s = sim!();
    s.type_str("je vais a l'ecole demain, c'est tres bien ");
    let t = s.text();
    assert!(t.contains("l'école"), "{t}");
    assert!(t.contains("très"), "{t}");
    assert!(t.contains("demain"), "{t}");
}

#[test]
fn backspace_right_after_a_correction_restores_the_word_and_two_reverts_make_it_permanent() {
    let mut s = sim!();
    s.type_str("teh ");
    assert_eq!(s.text(), "The ");
    s.type_str("\u{8}");
    assert_eq!(s.text(), "teh ", "exactly what was typed, space included");
    assert_eq!(s.undos, 1);
    // (counted once the word is kept: when the next word starts)
    assert!(s.reverts.is_empty());
    // the same session: the pair is suppressed, the word stays
    s.type_str("teh ");
    assert_eq!(s.reverts, vec![RevertOutcome::Session]);
    assert_eq!(s.text(), "teh teh ");
    assert_eq!(s.corrections.len(), 1);
    // a new session: corrected again, reverted again and kept: permanent
    s.new_session();
    s.type_str("teh \u{8}x");
    assert_eq!(s.text(), "teh x");
    assert_eq!(s.reverts.last(), Some(&RevertOutcome::Learned("teh".into())));
    s.new_session();
    s.type_str("teh ");
    assert_eq!(s.text(), "teh ", "learned: never corrected again");
    assert!(s.engine.personal().is_user_or_learned_word("teh"));
}

#[test]
fn backspace_later_than_five_seconds_is_a_plain_backspace() {
    let mut s = sim!();
    s.run(&[Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::Key(' '), Tap::Wait(5_000), Tap::Backspace]);
    assert_eq!(s.text(), "The");
    assert_eq!(s.undos, 0);
}

#[test]
fn retyping_the_original_at_the_same_spot_counts_as_a_revert() {
    let mut s = sim!();
    s.type_str("teh x");
    assert_eq!(s.text(), "The x");
    s.type_str("\u{8}\u{8}\u{8}\u{8}\u{8}");
    assert_eq!(s.text(), "");
    s.type_str("teh ");
    assert_eq!(s.text(), "teh ", "the original stays");
    assert_eq!(s.reverts, vec![RevertOutcome::Session]);
    assert_eq!(s.undos, 0);
}

#[test]
fn keys_held_during_a_correction_come_back_in_order_and_disarm_undo() {
    let mut s = sim!();
    s.run(&[Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::During(taps("cat ")), Tap::Key(' ')]);
    assert_eq!(s.text(), "The cat ");
    assert_eq!(s.machine.text(), "The cat ");
    assert_eq!(s.corrections.len(), 1);
    // Backspace now is a plain Backspace: keys came between
    s.type_str("\u{8}");
    assert_eq!(s.text(), "The cat");
    assert_eq!(s.undos, 0);
}

#[test]
fn shortcuts_navigation_and_clicks_reset_the_word() {
    let mut s = sim!();
    s.run(&[Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::Ctrl('a'), Tap::Key(' ')]);
    assert_eq!(s.text(), "teh ");
    s.run(&[Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::Left, Tap::Key(' ')]);
    assert_eq!(s.text(), "teh te h");
    // (after a click the previous word is unknown: a cheap slip into a very common short word
    // is still fixed, but with no sentence capital)
    s.run(&[Tap::Click, Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::Key(' ')]);
    assert_eq!(s.text(), "teh te hthe ");
    s.type_str("becuase ");
    assert_eq!(s.text(), "teh te hthe because ", "after a click: fixed, but no sentence capital");
    assert_eq!(s.corrections.len(), 2);
}

#[test]
fn enter_is_a_boundary_and_starts_a_new_sentence() {
    let mut s = sim!();
    s.type_str("teh cat\nteh dog ");
    assert_eq!(s.text(), "The cat\nThe dog ");
    assert_eq!(s.corrections.len(), 2);
    // no undo after Enter: the line may be gone (the Backspace just deletes the newline)
    s.type_str("teh\n\u{8}");
    assert_eq!(s.text(), "The cat\nThe dog the");
    assert_eq!(s.corrections.len(), 3);
    assert_eq!(s.undos, 0);
}

#[test]
fn in_a_chat_box_enter_sends_and_the_next_line_starts_fresh() {
    let Some(e) = engine() else { return };
    let mut s = Sim::new(e, FieldKind::Chat);
    s.type_str("teh cat\n");
    assert_eq!(s.text(), "The cat\n");
    s.field.clear();
    s.caret = 0;
    s.type_str("teh dog ");
    assert_eq!(s.text(), "The dog ");
    assert_eq!(s.machine.text(), "The dog ");
}

#[test]
fn names_typed_before_are_never_touched() {
    let mut s = sim!();
    s.type_str("Veyrith ");
    let first = s.text();
    s.new_session();
    s.type_str("hello Veyrith ");
    assert!(s.text().ends_with("Veyrith "), "{} then {}", first, s.text());
    assert!(s.corrections.iter().all(|(t, _)| t != "Veyrith"), "{:?}", s.corrections);
}

#[test]
fn an_undo_followed_by_a_hand_fix_learns_only_the_hand_fix() {
    // the user's case: a typo, a wrong correction, Backspace, then the word written by hand
    let mut s = sim!();
    for _ in 0..3 {
        s.new_session();
        s.type_str("teh ");
        assert_eq!(s.text(), "The ");
        // undo, delete the space and two letters, write "tea"
        s.type_str("\u{8}\u{8}\u{8}\u{8}ea ");
        assert_eq!(s.text(), "Tea ", "the sentence capital is the engine's");
        s.type_str("now ");
    }
    assert!(s.reverts.is_empty(), "never a 'keep as typed'");
    assert!(!s.engine.personal().is_user_or_learned_word("teh"), "the typo is not learned as a word");
    assert!(s.engine.personal().pair_stats("teh", "tea").is_some_and(|p| p.self_corrections > 0.0));
    // "the" was never marked wrong: a new session corrects to a word again
    s.new_session();
    s.type_str("teh ");
    assert_ne!(s.text(), "teh ");
}

#[test]
fn rapid_bilingual_soak_with_elisions_contractions_and_splits() {
    let mut s = sim!();
    s.type_str("im sure teh cat dont want that. ");
    let t1 = s.text();
    assert!(t1.contains("I'm"), "{t1}");
    assert!(t1.contains("the cat"), "{t1}");
    assert!(t1.contains("don't"), "{t1}");
    // French context with elision & accent repair
    s.type_str("je vais a l'ecole demain, c'est tres bien ");
    let t2 = s.text();
    assert!(t2.contains("l'école"), "{t2}");
    assert!(t2.contains("très"), "{t2}");
    assert_eq!(s.text(), s.machine.text());
}

#[test]
fn multi_word_suggestion_and_punctuation_cleanup() {
    let mut s = sim!();
    s.type_str("please ");
    let mut out = vec![];
    let (bs, ins) = s.machine.accept_suggestion("let me", false, &mut out).expect("accept multi-word");
    for _ in 0..bs {
        s.field.pop();
    }
    s.field.extend(ins.chars());
    s.caret = s.field.len();
    assert_eq!(s.text(), "Please let me ");
    s.type_str("know.");
    assert_eq!(s.text(), "Please let me know.");
    assert_eq!(s.machine.text(), "Please let me know.");
}

#[test]
fn long_session_before_cap_preserves_recent_context() {
    let mut s = sim!();
    for _ in 0..45 {
        s.type_str("The cat sat on the mat. ");
    }
    assert!(s.text().len() > 1_050);
    s.type_str("teh ");
    assert!(s.text().ends_with("The "), "expected sentence-start correction after trim: {}", &s.text()[s.text().len().saturating_sub(40)..]);
    assert!(s.text().ends_with(&s.machine.text()));
    assert!(s.machine.text().len() <= 1_024);
    // Immediate Backspace undo still restores "teh " accurately
    s.type_str("\u{8}");
    assert!(s.text().ends_with("teh "), "expected undo after trim: {}", &s.text()[s.text().len().saturating_sub(40)..]);
    assert!(s.text().ends_with(&s.machine.text()));
    assert_eq!(s.undos, 1);
}
