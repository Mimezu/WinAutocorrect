//! A headless model of the whole keystroke path, shared by the replay tests
//! (`tests/replay.rs`) and the typing bench (`bin/type-bench.rs`): a fake hook (the pure
//! `hook_verdict` with the hook's own bookkeeping), the dead-key composer over a
//! US-International table, the `typing::Machine`, a real `Engine`, and a fake injector that
//! applies the machine's actions to a `String` with a caret. Nothing here touches Windows.

use engine::{Engine, FieldKind, RevertOutcome, TypedOutcome};

use crate::compose::{Composer, DeadKeys};
use crate::typing::{Action, Boundary, Field, HookState, HookVerdict, KeyIn, KeyKind, Learn, Machine, RawKey, hook_verdict, is_boundary_char};

const VK_SPACE: u32 = 0x20;
const VK_RETURN: u32 = 0x0D;
const VK_BACK: u32 = 0x08;
const VK_LEFT: u32 = 0x25;

/// One key press as the user makes it.
#[derive(Clone, Debug)]
pub enum Tap {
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

pub fn taps(s: &str) -> Vec<Tap> {
    s.chars()
        .map(|c| match c {
            '\n' => Tap::Enter,
            '\u{8}' => Tap::Backspace,
            c => Tap::Key(c),
        })
        .collect()
}

pub struct Sim {
    pub engine: Engine,
    pub machine: Machine,
    composer: Composer,
    table: DeadKeys,
    pub hook: HookState,
    undo_at: u64,
    pub seq: u64,
    pub t: u64,
    /// The app's text and caret.
    pub field: Vec<char>,
    pub caret: usize,
    /// The kernel's dead-key state as the app left it (shared with the hook).
    app_dead: Option<char>,
    during: Vec<Tap>,
    pub corrections: Vec<(String, String)>,
    pub undos: usize,
    pub reverts: Vec<RevertOutcome>,
    pub typed_outcomes: Vec<TypedOutcome>,
    /// Counters for the bench: arms, boundaries swallowed, swallowed boundaries passed on, and
    /// the time spent in `Machine::key` (ns) per key.
    pub arms: usize,
    pub swallowed: usize,
    pub passed: usize,
    pub key_ns: Vec<u64>,
    /// Print every action and the field after it (debugging).
    pub trace: bool,
}

impl Sim {
    pub fn new(engine: Engine, kind: FieldKind) -> Sim {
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
            arms: 0,
            swallowed: 0,
            passed: 0,
            key_ns: vec![],
            trace: false,
        }
    }

    pub fn text(&self) -> String {
        self.field.iter().collect()
    }

    pub fn new_session(&mut self) {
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

    pub fn tap(&mut self, tap: Tap, replay: bool) {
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
        if swallowed {
            self.swallowed += 1;
        }
        let mut out = vec![];
        let t0 = std::time::Instant::now();
        self.machine.key(k, &self.engine, &mut out);
        self.key_ns.push(t0.elapsed().as_nanos() as u64);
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
            if self.trace {
                eprintln!("  {a:?}   field={:?}", self.text());
            }
            match a {
                Action::Arm(seq) => {
                    self.hook.armed_seq = seq;
                    self.arms += 1;
                }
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
                    self.passed += 1;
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

    pub fn run(&mut self, taps: &[Tap]) {
        for t in taps {
            self.tap(t.clone(), false);
        }
    }

    pub fn type_str(&mut self, s: &str) {
        self.run(&taps(s));
    }
}

