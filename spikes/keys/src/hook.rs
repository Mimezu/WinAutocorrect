//! The WH_KEYBOARD_LL hook on its own above-normal-priority thread.
//!
//! The callback: timestamp, classify by `dwExtraInfo`, track modifiers, decide swallow / hold,
//! optionally `ToUnicodeEx` (flag 0x4 or 0), push a small struct to the engine channel, return.
//! It keeps timing statistics only, never content (the decoded chars go to the channel and the
//! engine decides what to keep).

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::qpc::{self, Hist};

/// dwExtraInfo markers.
pub const MARK_OURS: usize = 0x5741_4300_0000_0001; // corrections, undo, probes: the hook ignores for the model
pub const MARK_REPLAY: usize = 0x5741_4300_0000_0002; // replayed held keys: real typing, never held again
pub const MARK_TEST: usize = 0x5741_4300_0000_0003; // test harness "real" typing: treated exactly like the user's keys
pub const MARK_PROBE: usize = 0x5741_4300_0000_0004; // hook-liveness probe

pub const VK_PROBE: u16 = 0xE8; // unassigned
pub const VK_SLOW_PROBE: u16 = 0xE9; // unassigned; the callback sleeps on it when SLOW_PROBE_MS > 0

/// What the callback does with keys.
pub const MODE_PASS: u8 = 0; // hook installed, no decoding, nothing swallowed (timing only)
pub const MODE_DECODE4: u8 = 1; // ToUnicodeEx with flag 0x4
pub const MODE_DECODE0: u8 = 2; // ToUnicodeEx with flag 0 (expected to break dead keys)

pub static MODE: AtomicU8 = AtomicU8::new(MODE_PASS);
/// Layout handle the hook decodes with (set by whoever owns the foreground window in the test).
pub static DECODE_HKL: AtomicIsize = AtomicIsize::new(0);
/// Engine armed a correction for the word ending with hook sequence number N: a real Space down
/// with seq == ARMED_SEQ+1 is swallowed and held.
pub static ARMED_SEQ: AtomicU64 = AtomicU64::new(u64::MAX);
/// A correction just happened; a real Backspace down undoes it.
pub static UNDO_ARMED: AtomicBool = AtomicBool::new(false);
/// Correction in flight: real keys are swallowed and queued as `Held`.
pub static HOLDING: AtomicBool = AtomicBool::new(false);
pub static HOLD_START: AtomicI64 = AtomicI64::new(0);
pub static HOLD_ABORTED: AtomicBool = AtomicBool::new(false);
/// Safety valve: the hook stops holding after this many µs even if the engine is stuck.
pub static HOLD_ABORT_US: AtomicU32 = AtomicU32::new(40_000);
/// Serialises "hook pushes a Held event" against "engine drains the queue and clears HOLDING".
pub static HOLD_LOCK: AtomicBool = AtomicBool::new(false);
/// Early release: when the hook sees the first event of our own correction (SendInput has started
/// and the kernel now serialises input behind it), it clears HOLDING itself, provided nothing was
/// held in the meantime. The engine then has nothing to replay.
pub static EARLY: AtomicBool = AtomicBool::new(false);
pub static HELD_THIS_HOLD: AtomicU32 = AtomicU32::new(0);
pub static HOLD_END: AtomicI64 = AtomicI64::new(0);
pub static EARLY_RELEASES: AtomicU64 = AtomicU64::new(0);
pub static PROBES_SEEN: AtomicU64 = AtomicU64::new(0);
pub static OURS_SEEN: AtomicU64 = AtomicU64::new(0);
pub static SLOW_PROBE_MS: AtomicU32 = AtomicU32::new(0);
pub static SLOW_STRIKES: AtomicU32 = AtomicU32::new(0);
pub static CALLBACKS: AtomicU64 = AtomicU64::new(0);
pub static SWALLOWED: AtomicU64 = AtomicU64::new(0);
pub static HELD: AtomicU64 = AtomicU64::new(0);
/// QPC of the last probe event the hook saw (for injection latency).
pub static LAST_PROBE_T: AtomicI64 = AtomicI64::new(0);

pub static HIST_ALL: OnceLock<Hist> = OnceLock::new();
pub static HIST_DECODE: OnceLock<Hist> = OnceLock::new();
pub static HIST_TOUNICODE: OnceLock<Hist> = OnceLock::new();
pub static HIST_TOUNICODE0: OnceLock<Hist> = OnceLock::new();
pub fn hist_tounicode0() -> &'static Hist {
    HIST_TOUNICODE0.get_or_init(Hist::new)
}

pub fn hist_all() -> &'static Hist {
    HIST_ALL.get_or_init(Hist::new)
}
pub fn hist_decode() -> &'static Hist {
    HIST_DECODE.get_or_init(Hist::new)
}
pub fn hist_tounicode() -> &'static Hist {
    HIST_TOUNICODE.get_or_init(Hist::new)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Typed by the user (or TEST/REPLAY-marked), passed through to the app.
    Real,
    /// Swallowed while HOLDING; must be replayed.
    Held,
    /// Our own injection (correction/undo/probe) passing through.
    Ours,
    /// The boundary key (Space) swallowed to start a correction.
    Boundary,
    /// Backspace swallowed to undo the last correction.
    Undo,
    /// Real key with Ctrl / left Alt / Win: a shortcut, model reset.
    Shortcut,
    /// The hold safety valve fired on this key (passed through).
    HoldAbort,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Mods {
    pub lshift: bool,
    pub rshift: bool,
    pub lctrl: bool,
    pub rctrl: bool,
    pub lalt: bool,
    pub ralt: bool,
    pub lwin: bool,
    pub rwin: bool,
    pub caps: bool,
}

impl Mods {
    pub fn shift(&self) -> bool {
        self.lshift || self.rshift
    }
    /// AltGr = right Alt (Windows also fakes a left Ctrl down with it).
    pub fn altgr(&self) -> bool {
        self.ralt
    }
    /// A shortcut modifier: Ctrl (not the AltGr fake), left Alt, Win.
    pub fn shortcut(&self) -> bool {
        (self.lctrl && !self.ralt) || self.rctrl || self.lalt || self.lwin || self.rwin
    }
    pub fn key_state(&self) -> [u8; 256] {
        let mut ks = [0u8; 256];
        let mut set = |vk: VIRTUAL_KEY| ks[vk.0 as usize] = 0x80;
        if self.lshift {
            set(VK_LSHIFT);
        }
        if self.rshift {
            set(VK_RSHIFT);
        }
        if self.shift() {
            set(VK_SHIFT);
        }
        if self.lctrl {
            set(VK_LCONTROL);
        }
        if self.rctrl {
            set(VK_RCONTROL);
        }
        if self.lalt {
            set(VK_LMENU);
        }
        if self.ralt {
            set(VK_RMENU);
            // AltGr: the layout wants Ctrl+Alt
            set(VK_LCONTROL);
            set(VK_CONTROL);
            set(VK_MENU);
        }
        if self.lctrl || self.rctrl {
            set(VK_CONTROL);
        }
        if self.lalt || self.ralt {
            set(VK_MENU);
        }
        if self.lwin {
            set(VK_LWIN);
        }
        if self.rwin {
            set(VK_RWIN);
        }
        if self.caps {
            ks[VK_CAPITAL.0 as usize] |= 0x01;
        }
        ks
    }
    fn update(&mut self, vk: u32, down: bool) {
        match VIRTUAL_KEY(vk as u16) {
            VK_LSHIFT => self.lshift = down,
            VK_RSHIFT => self.rshift = down,
            VK_LCONTROL => self.lctrl = down,
            VK_RCONTROL => self.rctrl = down,
            VK_LMENU => self.lalt = down,
            VK_RMENU => self.ralt = down,
            VK_LWIN => self.lwin = down,
            VK_RWIN => self.rwin = down,
            VK_CAPITAL => {
                if down {
                    self.caps = !self.caps;
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Ev {
    pub t: i64,
    pub seq: u64,
    pub vk: u32,
    pub scan: u32,
    pub flags: u32,
    pub extra: usize,
    pub up: bool,
    pub kind: Kind,
    /// ToUnicodeEx return value (0 = nothing, <0 = dead key, n = n UTF-16 units), or i32::MIN if not decoded.
    pub ret: i32,
    pub chars: [u16; 4],
    pub mods: Mods,
}

struct Local {
    mods: Mods,
    seq: u64,
    swallow_up: Option<u32>,
    /// vks whose down we passed through as Shortcut while a modifier was held: nothing special.
    repeat_down: [bool; 256],
}

thread_local! {
    static LOCAL: RefCell<Local> = RefCell::new(Local {
        mods: Mods::default(),
        seq: 0,
        swallow_up: None,
        repeat_down: [false; 256],
    });
}

static TX: OnceLock<Mutex<Option<Sender<Ev>>>> = OnceLock::new();

fn tx() -> &'static Mutex<Option<Sender<Ev>>> {
    TX.get_or_init(|| Mutex::new(None))
}

#[inline]
fn push(ev: Ev) {
    // The mutex is only ever held for a clone by the owner at startup; try_lock keeps the callback
    // from blocking on it in the pathological case.
    if let Ok(g) = tx().try_lock() {
        if let Some(s) = g.as_ref() {
            let _ = s.send(ev);
        }
    }
}

pub fn hold_lock() {
    let mut spins = 0u32;
    while HOLD_LOCK.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        spins += 1;
        if spins > 200 {
            std::thread::yield_now();
        } else {
            std::hint::spin_loop();
        }
    }
}
pub fn hold_unlock() {
    HOLD_LOCK.store(false, Ordering::Release);
}

#[inline]
fn is_mod(vk: u32) -> bool {
    matches!(
        VIRTUAL_KEY(vk as u16),
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT | VK_LCONTROL | VK_RCONTROL | VK_CONTROL | VK_LMENU | VK_RMENU | VK_MENU | VK_LWIN | VK_RWIN | VK_CAPITAL
    )
}

unsafe extern "system" fn proc_(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wp, lp);
    }
    let t0 = qpc::now();
    CALLBACKS.fetch_add(1, Ordering::Relaxed);
    let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
    let msg = wp.0 as u32;
    let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    let vk = k.vkCode;
    let extra = k.dwExtraInfo;
    let injected = k.flags.0 & LLKHF_INJECTED.0 != 0;
    let mode = MODE.load(Ordering::Relaxed);

    let mut result = LRESULT(0); // 0 = pass on, 1 = swallow
    let mut decoded = false;

    LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        l.seq += 1;
        let seq = l.seq;
        let mut ev = Ev { t: t0, seq, vk, scan: k.scanCode, flags: k.flags.0, extra, up, kind: Kind::Real, ret: i32::MIN, chars: [0; 4], mods: l.mods };

        // 1. Our own injections and probes: never held, never decoded, never swallowed.
        if injected && (extra == MARK_OURS || extra == MARK_PROBE) {
            if extra == MARK_PROBE {
                PROBES_SEEN.fetch_add(1, Ordering::Relaxed);
                LAST_PROBE_T.store(t0, Ordering::Relaxed);
                let slow = SLOW_PROBE_MS.load(Ordering::Relaxed);
                if slow > 0 && vk == VK_SLOW_PROBE as u32 && !up {
                    SLOW_STRIKES.fetch_add(1, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(slow as u64));
                }
            } else {
                OURS_SEEN.fetch_add(1, Ordering::Relaxed);
                if EARLY.load(Ordering::Relaxed) && !up && HOLDING.load(Ordering::Acquire) {
                    hold_lock();
                    if HOLDING.load(Ordering::Acquire) && HELD_THIS_HOLD.load(Ordering::Relaxed) == 0 {
                        HOLD_END.store(t0, Ordering::Relaxed);
                        HOLDING.store(false, Ordering::Release);
                        EARLY_RELEASES.fetch_add(1, Ordering::Relaxed);
                    }
                    hold_unlock();
                }
            }
            ev.kind = Kind::Ours;
            push(ev);
            return;
        }
        let replay = injected && extra == MARK_REPLAY;

        // 2. The up of a key we swallowed on the way down.
        if up && l.swallow_up == Some(vk) {
            l.swallow_up = None;
            SWALLOWED.fetch_add(1, Ordering::Relaxed);
            result = LRESULT(1);
            ev.kind = Kind::Boundary;
            push(ev);
            return;
        }

        if mode == MODE_PASS {
            l.mods.update(vk, !up);
            ev.mods = l.mods;
            push(ev);
            return;
        }

        // 3. Hold-and-replay: while a correction is in flight, real keys are queued (replayed ones
        //    pass; they are the queue coming back).
        if !replay && HOLDING.load(Ordering::Acquire) {
            let elapsed = qpc::ticks_to_us(t0 - HOLD_START.load(Ordering::Relaxed));
            if elapsed > HOLD_ABORT_US.load(Ordering::Relaxed) as f64 {
                HOLD_ABORTED.store(true, Ordering::Release);
                HOLDING.store(false, Ordering::Release);
                ev.kind = Kind::HoldAbort;
                l.mods.update(vk, !up);
                ev.mods = l.mods;
                push(ev);
                return;
            }
            hold_lock();
            let still = HOLDING.load(Ordering::Acquire);
            if still {
                HELD.fetch_add(1, Ordering::Relaxed);
                HELD_THIS_HOLD.fetch_add(1, Ordering::Relaxed);
                ev.kind = Kind::Held;
                push(ev);
                hold_unlock();
                result = LRESULT(1);
                return;
            }
            hold_unlock();
            // the engine finished between our load and the lock: fall through as a real key
        }

        l.mods.update(vk, !up);
        ev.mods = l.mods;
        let mods = l.mods;

        if up || is_mod(vk) {
            push(ev);
            return;
        }

        // 4. A real key down.
        let armed = ARMED_SEQ.load(Ordering::Acquire);
        let undo = UNDO_ARMED.swap(false, Ordering::AcqRel);
        if mods.shortcut() {
            ev.kind = Kind::Shortcut;
            ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);
            push(ev);
            return;
        }
        if vk == VK_SPACE.0 as u32 && armed != u64::MAX && armed == l.last_char_seq_marker() {
            // boundary of an armed word: swallow and hold
            l.swallow_up = Some(vk);
            ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);
            HOLD_ABORTED.store(false, Ordering::Relaxed);
            HELD_THIS_HOLD.store(0, Ordering::Relaxed);
            HOLD_START.store(t0, Ordering::Relaxed);
            HOLDING.store(true, Ordering::Release);
            SWALLOWED.fetch_add(1, Ordering::Relaxed);
            ev.kind = Kind::Boundary;
            push(ev);
            result = LRESULT(1);
            return;
        }
        if vk == VK_BACK.0 as u32 && undo {
            l.swallow_up = Some(vk);
            HOLD_ABORTED.store(false, Ordering::Relaxed);
            HELD_THIS_HOLD.store(0, Ordering::Relaxed);
            HOLD_START.store(t0, Ordering::Relaxed);
            HOLDING.store(true, Ordering::Release);
            SWALLOWED.fetch_add(1, Ordering::Relaxed);
            ev.kind = Kind::Undo;
            push(ev);
            result = LRESULT(1);
            return;
        }
        // any other real key down disarms
        ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);

        // decode
        let flags = if mode == MODE_DECODE0 { 0 } else { 0x4 };
        let hkl = DECODE_HKL.load(Ordering::Relaxed);
        let hkl = if hkl == 0 { None } else { Some(HKL(hkl as *mut _)) };
        let ks = mods.key_state();
        let mut buf = [0u16; 4];
        let t1 = qpc::now();
        let r = ToUnicodeEx(vk, k.scanCode, &ks, &mut buf, flags, hkl);
        if flags == 0 { hist_tounicode0() } else { hist_tounicode() }.record(qpc::now() - t1);
        ev.ret = r;
        ev.chars = buf;
        decoded = true;
        l.mark_char_seq(seq);
        push(ev);
    });

    let dt = qpc::now() - t0;
    if vk == VK_SLOW_PROBE as u32 {
        return if result.0 != 0 { result } else { CallNextHookEx(None, code, wp, lp) };
    }
    hist_all().record(dt);
    if decoded {
        hist_decode().record(dt);
    }
    if result.0 != 0 { result } else { CallNextHookEx(None, code, wp, lp) }
}

impl Local {
    /// The engine arms with the seq of the last decoded key-down; the Space must be the very next
    /// decoded-class key. We keep the last decoded seq here.
    fn last_char_seq_marker(&self) -> u64 {
        LAST_CHAR_SEQ.load(Ordering::Relaxed)
    }
    fn mark_char_seq(&mut self, seq: u64) {
        LAST_CHAR_SEQ.store(seq, Ordering::Relaxed);
    }
}
pub static LAST_CHAR_SEQ: AtomicU64 = AtomicU64::new(0);

// ---- the hook thread -------------------------------------------------------------------------

const WM_INSTALL: u32 = WM_APP + 1;
const WM_UNINSTALL: u32 = WM_APP + 2;

pub struct HookThread {
    tid: u32,
    installed: std::sync::Arc<AtomicBool>,
    /// result of the last install/uninstall request: 1 = ok, 2 = failed
    ack: std::sync::Arc<AtomicU8>,
}

static CAPS_SEEDED: AtomicBool = AtomicBool::new(false);

/// Start the hook thread (not yet hooked) and return the engine's receiver.
pub fn start() -> (HookThread, Receiver<Ev>) {
    let (tx_ev, rx) = mpsc::channel::<Ev>();
    *tx().lock().unwrap() = Some(tx_ev);
    let installed = std::sync::Arc::new(AtomicBool::new(false));
    let ack = std::sync::Arc::new(AtomicU8::new(0));
    let (tx_tid, rx_tid) = mpsc::channel::<u32>();
    let inst2 = installed.clone();
    let ack2 = ack.clone();
    std::thread::Builder::new()
        .name("ll-hook".into())
        .spawn(move || unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            if !CAPS_SEEDED.swap(true, Ordering::Relaxed) {
                let caps = GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0;
                LOCAL.with(|l| l.borrow_mut().mods.caps = caps);
            }
            let _ = tx_tid.send(GetCurrentThreadId());
            let mut hook: Option<HHOOK> = None;
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                match msg.message {
                    WM_INSTALL => {
                        if hook.is_none() {
                            match SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc_), None, 0) {
                                Ok(h) => {
                                    hook = Some(h);
                                    inst2.store(true, Ordering::Release);
                                    ack2.store(1, Ordering::Release);
                                }
                                Err(_) => ack2.store(2, Ordering::Release),
                            }
                        } else {
                            ack2.store(1, Ordering::Release);
                        }
                    }
                    WM_UNINSTALL => {
                        let ok = match hook.take() {
                            Some(h) => UnhookWindowsHookEx(h).is_ok(),
                            None => true,
                        };
                        inst2.store(false, Ordering::Release);
                        ack2.store(if ok { 1 } else { 2 }, Ordering::Release);
                    }
                    _ => {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            if let Some(h) = hook {
                let _ = UnhookWindowsHookEx(h);
            }
        })
        .expect("hook thread");
    let tid = rx_tid.recv().expect("hook thread id");
    (HookThread { tid, installed, ack }, rx)
}

impl HookThread {
    fn request(&self, m: u32) -> bool {
        self.ack.store(0, Ordering::Release);
        unsafe {
            if PostThreadMessageW(self.tid, m, WPARAM(0), LPARAM(0)).is_err() {
                return false;
            }
        }
        let t0 = std::time::Instant::now();
        loop {
            match self.ack.load(Ordering::Acquire) {
                1 => return true,
                2 => return false,
                _ => {}
            }
            if t0.elapsed() > Duration::from_secs(3) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    /// Install (idempotent). `mode` is applied first.
    pub fn install(&self, mode: u8) -> bool {
        MODE.store(mode, Ordering::Release);
        self.request(WM_INSTALL)
    }
    pub fn uninstall(&self) -> bool {
        self.request(WM_UNINSTALL)
    }
    pub fn installed(&self) -> bool {
        self.installed.load(Ordering::Acquire)
    }
    pub fn set_mode(&self, mode: u8) {
        MODE.store(mode, Ordering::Release);
    }
}
