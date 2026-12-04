//! The engine thread: word model, dead-key composer, the one-word lexicon ("teh" → "the"),
//! correction with hold-and-replay, Backspace undo. It owns every SendInput of a correction.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::decode::{Composer, Layout};
use crate::hook::{self, Ev, Kind, MARK_OURS, MARK_REPLAY};
use crate::inject;
use crate::qpc;

#[derive(Clone, Debug)]
pub struct TlEntry {
    pub t_us: f64,
    pub kind: Kind,
    pub vk: u32,
    pub up: bool,
    pub text: String,
    pub holding: bool,
}

#[derive(Clone, Debug, Default)]
pub struct HoldRec {
    /// hook saw the boundary → HOLDING cleared
    pub hold_us: f64,
    /// hook saw the boundary → engine woke up
    pub wake_us: f64,
    /// the correction's SendInput call itself
    pub send_us: f64,
    pub held_keys: usize,
    pub replay_rounds: usize,
    pub aborted: bool,
    pub undo: bool,
}

#[derive(Default)]
pub struct Shared {
    pub decoded: String,
    pub timeline: Vec<TlEntry>,
    pub holds: Vec<HoldRec>,
    pub corrections: u64,
    pub undos: u64,
    pub aborts: u64,
    pub late_held: u64,
    pub missed_boundaries: u64,
    /// Never keep or print content (manual mode).
    pub quiet: bool,
    pub t0: i64,
    pub layout: Arc<Layout>,
    pub lex: HashMap<String, String>,
}

impl Shared {
    pub fn reset_trial(&mut self) {
        self.decoded.clear();
        self.timeline.clear();
        self.holds.clear();
        self.t0 = qpc::now();
    }
}

pub type SharedRef = Arc<Mutex<Shared>>;

/// Automated runs set this to the test window: the engine then refuses to inject a correction
/// while another window is in front (it passes the swallowed key on instead). 0 = no check.
pub static REQUIRED_FG: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn fg_ok() -> bool {
    let want = REQUIRED_FG.load(Ordering::Relaxed);
    want == 0 || unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize } == want
}

struct Engine {
    rx: Receiver<Ev>,
    sh: SharedRef,
    word: String,
    comp: Composer,
    last_fix: Option<(String, String)>,
    /// events pulled out of the channel during a correction, to process after it
    pending: VecDeque<Ev>,
}

pub fn start(rx: Receiver<Ev>, layout: Arc<Layout>, quiet: bool) -> SharedRef {
    let mut lex = HashMap::new();
    lex.insert("teh".to_string(), "the".to_string());
    let sh = Arc::new(Mutex::new(Shared { quiet, layout, lex, t0: qpc::now(), ..Default::default() }));
    let sh2 = sh.clone();
    std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || {
            let mut e = Engine { rx, sh: sh2, word: String::new(), comp: Composer::default(), last_fix: None, pending: VecDeque::new() };
            e.run();
        })
        .expect("engine thread");
    sh
}

impl Engine {
    fn run(&mut self) {
        loop {
            let ev = match self.pending.pop_front() {
                Some(e) => e,
                None => match self.rx.recv() {
                    Ok(e) => e,
                    Err(_) => return,
                },
            };
            self.handle(ev);
        }
    }

    fn tl(&self, ev: &Ev, text: &str) {
        let mut sh = self.sh.lock().unwrap();
        if sh.timeline.len() < 4000 {
            let t_us = qpc::ticks_to_us(ev.t - sh.t0);
            let text = if sh.quiet { String::new() } else { text.to_string() };
            sh.timeline.push(TlEntry { t_us, kind: ev.kind, vk: ev.vk, up: ev.up, text, holding: hook::HOLDING.load(Ordering::Relaxed) });
        }
    }

    fn handle(&mut self, ev: Ev) {
        match ev.kind {
            Kind::Ours => self.tl(&ev, ""),
            Kind::Shortcut => {
                self.word.clear();
                self.comp.reset();
                self.tl(&ev, "");
            }
            Kind::HoldAbort => {
                self.sh.lock().unwrap().aborts += 1;
                self.tl(&ev, "");
                self.feed_real(ev);
            }
            Kind::Held => {
                // a held key reaching us outside a correction: the hold was already released
                // (or aborted); replay it now so nothing is lost
                self.sh.lock().unwrap().late_held += 1;
                self.tl(&ev, "late");
                inject::send(&[inject::replay_event(ev.vk, ev.scan, ev.flags, ev.up, MARK_REPLAY)]);
            }
            Kind::Boundary => {
                if ev.up {
                    self.tl(&ev, "");
                } else {
                    self.correct(ev);
                }
            }
            Kind::Undo => {
                if ev.up {
                    self.tl(&ev, "");
                } else {
                    self.undo(ev);
                }
            }
            Kind::Real => self.feed_real(ev),
        }
    }

    fn feed_real(&mut self, ev: Ev) {
        if ev.up {
            self.tl(&ev, "");
            return;
        }
        if ev.ret == i32::MIN {
            self.tl(&ev, "");
            return;
        }
        // navigation keys reset the word model
        if matches!(VIRTUAL_KEY(ev.vk as u16), VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_DELETE | VK_INSERT | VK_TAB | VK_RETURN | VK_ESCAPE) {
            self.word.clear();
            self.comp.reset();
            self.tl(&ev, "");
            return;
        }
        if ev.vk == VK_BACK.0 as u32 {
            self.word.pop();
            let mut sh = self.sh.lock().unwrap();
            if !sh.quiet {
                sh.decoded.pop();
            }
            drop(sh);
            self.tl(&ev, "\u{8}");
            return;
        }
        let text = {
            let sh = self.sh.lock().unwrap();
            let lay = sh.layout.clone();
            drop(sh);
            self.comp.feed(&lay, ev.ret, &ev.chars, ev.vk)
        };
        for c in text.chars() {
            if c.is_alphabetic() {
                self.word.push(c);
            } else {
                self.word.clear();
            }
        }
        let armed = {
            let sh = self.sh.lock().unwrap();
            sh.lex.contains_key(&self.word)
        };
        if armed {
            hook::ARMED_SEQ.store(ev.seq, Ordering::Release);
        }
        {
            let mut sh = self.sh.lock().unwrap();
            if !sh.quiet {
                sh.decoded.push_str(&text);
            }
        }
        self.tl(&ev, &text);
    }

    /// Drain the channel under the hold lock; replay held keys; release the hold. Returns
    /// (held keys replayed, replay rounds).
    fn release_hold(&mut self) -> (usize, usize, bool) {
        let mut rounds = 0usize;
        let mut total = 0usize;
        loop {
            hook::hold_lock();
            let early = !hook::HOLDING.load(Ordering::Acquire); // the hook released it on our first event
            let mut held: Vec<Ev> = vec![];
            while let Ok(e) = self.rx.try_recv() {
                if e.kind == Kind::Held {
                    held.push(e);
                } else {
                    self.pending.push_back(e);
                }
            }
            if held.is_empty() {
                if total == 0 {
                    hook::UNDO_ARMED.store(true, Ordering::Release);
                }
                hook::HOLDING.store(false, Ordering::Release);
                hook::hold_unlock();
                return (total, rounds, early);
            }
            hook::hold_unlock();
            rounds += 1;
            total += held.len();
            let inputs: Vec<_> = held.iter().map(|e| inject::replay_event(e.vk, e.scan, e.flags, e.up, MARK_REPLAY)).collect();
            inject::send(&inputs);
            for e in &held {
                self.tl(e, "");
            }
        }
    }

    fn correct(&mut self, ev: Ev) {
        let t_wake = qpc::now();
        let fix = { self.sh.lock().unwrap().lex.get(&self.word).cloned() };
        let Some(fix) = fix else {
            // the hook armed on a word we no longer have (should not happen)
            self.sh.lock().unwrap().missed_boundaries += 1;
            inject::send(&[inject::vk_event(VK_SPACE.0, 0, false, MARK_REPLAY), inject::vk_event(VK_SPACE.0, 0, true, MARK_REPLAY)]);
            self.release_hold();
            self.word.clear();
            self.tl(&ev, "boundary: no word");
            return;
        };
        if hook::HOLD_ABORTED.load(Ordering::Acquire) {
            self.sh.lock().unwrap().aborts += 1;
            inject::send(&[inject::vk_event(VK_SPACE.0, 0, false, MARK_REPLAY), inject::vk_event(VK_SPACE.0, 0, true, MARK_REPLAY)]);
            self.word.clear();
            self.tl(&ev, "boundary: aborted before send");
            return;
        }
        if !fg_ok() {
            // automated run and another window took the front: no correction, the swallowed
            // Space and any held keys pass on
            self.sh.lock().unwrap().aborts += 1;
            inject::send(&[inject::vk_event(VK_SPACE.0, 0, false, MARK_REPLAY), inject::vk_event(VK_SPACE.0, 0, true, MARK_REPLAY)]);
            self.release_hold();
            hook::UNDO_ARMED.store(false, Ordering::Release);
            self.word.clear();
            self.tl(&ev, "boundary: foreground is not the test window, correction skipped");
            return;
        }
        let mut inputs = vec![];
        for _ in 0..self.word.chars().count() {
            inputs.push(inject::vk_event(VK_BACK.0, 0, false, MARK_OURS));
            inputs.push(inject::vk_event(VK_BACK.0, 0, true, MARK_OURS));
        }
        inputs.extend(inject::unicode_text(&fix, MARK_OURS));
        inputs.extend(inject::unicode_text(" ", MARK_OURS));
        let t_s0 = qpc::now();
        let n = inject::send(&inputs);
        let t_s1 = qpc::now();
        let (held, rounds, early) = self.release_hold();
        let t_end = if early { hook::HOLD_END.load(Ordering::Relaxed) } else { qpc::now() };
        let orig = std::mem::take(&mut self.word);
        self.comp.reset();
        self.last_fix = Some((orig.clone(), fix.clone()));
        let mut sh = self.sh.lock().unwrap();
        sh.corrections += 1;
        if !sh.quiet {
            let n_del = orig.chars().count();
            for _ in 0..n_del {
                sh.decoded.pop();
            }
            sh.decoded.push_str(&fix);
            sh.decoded.push(' ');
        }
        sh.holds.push(HoldRec {
            hold_us: qpc::ticks_to_us(t_end - ev.t),
            wake_us: qpc::ticks_to_us(t_wake - ev.t),
            send_us: qpc::ticks_to_us(t_s1 - t_s0),
            held_keys: held,
            replay_rounds: rounds,
            aborted: hook::HOLD_ABORTED.load(Ordering::Relaxed),
            undo: false,
        });
        drop(sh);
        let label = if n as usize == inputs.len() { format!("correct {}→{}", orig, fix) } else { format!("SendInput sent {}/{}", n, inputs.len()) };
        self.tl(&ev, &label);
    }

    fn undo(&mut self, ev: Ev) {
        let t_wake = qpc::now();
        let fix = if fg_ok() { self.last_fix.take() } else { None };
        let Some((orig, fix)) = fix else {
            // nothing to undo (or another window is in front): pass a plain Backspace on
            inject::send(&[inject::vk_event(VK_BACK.0, 0, false, MARK_REPLAY), inject::vk_event(VK_BACK.0, 0, true, MARK_REPLAY)]);
            self.release_hold();
            hook::UNDO_ARMED.store(false, Ordering::Release);
            self.tl(&ev, "undo: nothing");
            return;
        };
        let mut inputs = vec![];
        for _ in 0..(fix.chars().count() + 1) {
            inputs.push(inject::vk_event(VK_BACK.0, 0, false, MARK_OURS));
            inputs.push(inject::vk_event(VK_BACK.0, 0, true, MARK_OURS));
        }
        inputs.extend(inject::unicode_text(&orig, MARK_OURS));
        inputs.extend(inject::unicode_text(" ", MARK_OURS));
        let t_s0 = qpc::now();
        inject::send(&inputs);
        let t_s1 = qpc::now();
        let (held, rounds, early) = self.release_hold();
        hook::UNDO_ARMED.store(false, Ordering::Release); // an undo is not undoable
        let t_end = if early { hook::HOLD_END.load(Ordering::Relaxed) } else { qpc::now() };
        self.word.clear();
        let mut sh = self.sh.lock().unwrap();
        sh.undos += 1;
        if !sh.quiet {
            for _ in 0..(fix.chars().count() + 1) {
                sh.decoded.pop();
            }
            sh.decoded.push_str(&orig);
            sh.decoded.push(' ');
        }
        sh.holds.push(HoldRec {
            hold_us: qpc::ticks_to_us(t_end - ev.t),
            wake_us: qpc::ticks_to_us(t_wake - ev.t),
            send_us: qpc::ticks_to_us(t_s1 - t_s0),
            held_keys: held,
            replay_rounds: rounds,
            aborted: false,
            undo: true,
        });
        drop(sh);
        self.tl(&ev, &format!("undo {}→{}", fix, orig));
    }
}
