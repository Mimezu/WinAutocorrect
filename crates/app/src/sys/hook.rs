//! The WH_KEYBOARD_LL and WH_MOUSE_LL hooks on one above-normal-priority thread with nothing
//! else on it (spikes/keys/src/hook.rs, M0-keys §1, §4). The keyboard callback: ignore our own
//! marked events, track modifiers, hold real keys while a correction is in flight, pass
//! shortcuts (Ctrl / left Alt / Win), `ToUnicodeEx` with flag 0x4 and the foreground thread's
//! layout, decide with `typing::hook_verdict`, push a small `Ev` to the engine thread, return.
//! It swallows only: the boundary right after an armed word, Backspace while undo is armed
//! (within 5 s), Tab and Shift+Tab while a suggestion shows for the last key typed (Tab takes
//! the highlighted word, Shift+Tab moves the highlight), and held keys. A Ctrl press while a
//! suggestion shows dismisses it (the key itself passes). The mouse callback pushes button-downs only (a click resets
//! the word model). Timing goes to `stats`; no content is kept here.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::{GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEMOUSE, RegisterRawInputDevices};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::core::Msg;
use crate::settings::{CycleKeys, TakeKey};
use crate::stats::STATS;
use crate::sys::qpc;
use crate::typing::{HookState, HookVerdict, hook_verdict, is_boundary_char};

/// dwExtraInfo markers.
pub const MARK_OURS: usize = 0x5741_4300_0000_0001; // corrections, undo, replayed boundaries: ignored by the model
pub const MARK_REPLAY: usize = 0x5741_4300_0000_0002; // replayed held keys: real typing, never held again
pub const MARK_PROBE: usize = 0x5741_4300_0000_0004; // hook-liveness probe
/// The probe key: unassigned, types nothing (M0-keys §5).
pub const VK_PROBE: u16 = 0xE8;

/// Engine armed a correction for the word ending with hook sequence number N.
pub static ARMED_SEQ: AtomicU64 = AtomicU64::new(u64::MAX);
/// Sequence number of the last decoded key-down.
pub static LAST_CHAR_SEQ: AtomicU64 = AtomicU64::new(0);
/// A correction just happened; a real Backspace down undoes it (within UNDO_WINDOW_US).
pub static UNDO_ARMED: AtomicBool = AtomicBool::new(false);
pub static UNDO_ARMED_AT: AtomicI64 = AtomicI64::new(0);
pub const UNDO_WINDOW_US: f64 = crate::typing::UNDO_WINDOW_MS as f64 * 1000.0;
/// Correction in flight: real keys are swallowed and queued as `Held`.
pub static HOLDING: AtomicBool = AtomicBool::new(false);
pub static HOLD_START: AtomicI64 = AtomicI64::new(0);
pub static HOLD_ABORTED: AtomicBool = AtomicBool::new(false);
/// Safety valve: the hook stops holding after this many µs even if the engine is stuck.
pub static HOLD_ABORT_US: AtomicU32 = AtomicU32::new(40_000);
/// Serialises "hook pushes a Held event" against "engine drains the queue and clears HOLDING".
static HOLD_LOCK: AtomicBool = AtomicBool::new(false);
/// (a burst from a macro or a key repeat can pass 64 in a 40 ms hold)
pub const HELD_CAP: usize = 256;
const ZERO_EV: Ev = Ev { t: 0, seq: 0, vk: 0, scan: 0, flags: 0, up: false, kind: Kind::Held, ret: i32::MIN, chars: [0; 4], caps: false, shift: false, hkl: 0, fg: 0 };
/// Fixed-size ring buffer of held keys, written under `HOLD_LOCK` with zero heap allocations.
static mut HELD_BUF: [Ev; HELD_CAP] = [ZERO_EV; HELD_CAP];
static mut HELD_LEN: usize = 0;

/// Drain up to `HELD_CAP` held keys under `HOLD_LOCK`. If empty, clears `HOLDING` before
/// unlocking and returns `(0, true)`.
pub fn drain_held(out: &mut [Ev; HELD_CAP]) -> (usize, bool) {
    hold_lock();
    // SAFETY: `HELD_BUF` and `HELD_LEN` are only accessed while `HOLD_LOCK` is held.
    let n = unsafe { HELD_LEN };
    if n == 0 {
        HOLDING.store(false, Ordering::Release);
        hold_unlock();
        return (0, true);
    }
    unsafe {
        out[..n].copy_from_slice(&HELD_BUF[..n]);
        HELD_LEN = 0;
    }
    hold_unlock();
    (n, false)
}
pub static PROBES_SEEN: AtomicU64 = AtomicU64::new(0);
/// A suggestion shows for the key with this sequence number: Tab right after it takes it.
pub static SUGGEST_SEQ: AtomicU64 = AtomicU64::new(u64::MAX);
/// Sequence number of the last real key-down of any kind (Tab must come right after the key
/// the suggestion was made for).
pub static LAST_DOWN_SEQ: AtomicU64 = AtomicU64::new(0);
/// Words in the suggestion on screen, and the highlighted one (Shift+Tab moves it).
pub static SUGGEST_COUNT: AtomicU8 = AtomicU8::new(0);
pub static SUGGEST_PICK: AtomicU8 = AtomicU8::new(0);
/// The bubble's keys (settings): `TakeKey` in bits 0-1, `CycleKeys` in bits 2-3.
static SUGGEST_KEYS: AtomicU8 = AtomicU8::new(0);

/// What a key does to the suggestion on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BubbleKey {
    Take,
    Next,
    Prev,
}

/// The bubble's keys from the settings.
pub fn set_suggest_keys(take: TakeKey, cycle: CycleKeys) {
    let t = match take {
        TakeKey::Tab => 0,
        TakeKey::Right => 1,
        TakeKey::TabOrRight => 2,
    };
    let c = match cycle {
        CycleKeys::ShiftTab => 0,
        CycleKeys::ShiftLeftRight => 1,
        CycleKeys::ShiftUpDown => 2,
        CycleKeys::Off => 3,
    };
    SUGGEST_KEYS.store(t | c << 2, Ordering::Release);
}

pub fn suggest_keys() -> (TakeKey, CycleKeys) {
    let v = SUGGEST_KEYS.load(Ordering::Acquire);
    let take = match v & 3 {
        1 => TakeKey::Right,
        2 => TakeKey::TabOrRight,
        _ => TakeKey::Tab,
    };
    let cycle = match v >> 2 & 3 {
        1 => CycleKeys::ShiftLeftRight,
        2 => CycleKeys::ShiftUpDown,
        3 => CycleKeys::Off,
        _ => CycleKeys::ShiftTab,
    };
    (take, cycle)
}

/// What key `vk` (Shift held or not) does to a suggestion on screen with these keys; None: it
/// is an ordinary key (it passes, and the bubble goes).
pub fn bubble_key(vk: u32, shift: bool, take: TakeKey, cycle: CycleKeys) -> Option<BubbleKey> {
    let v = VIRTUAL_KEY(vk as u16);
    if shift {
        match (cycle, v) {
            (CycleKeys::ShiftTab, VK_TAB) | (CycleKeys::ShiftLeftRight, VK_RIGHT) | (CycleKeys::ShiftUpDown, VK_DOWN) => Some(BubbleKey::Next),
            (CycleKeys::ShiftLeftRight, VK_LEFT) | (CycleKeys::ShiftUpDown, VK_UP) => Some(BubbleKey::Prev),
            _ => None,
        }
    } else {
        match (take, v) {
            (TakeKey::Tab | TakeKey::TabOrRight, VK_TAB) | (TakeKey::Right | TakeKey::TabOrRight, VK_RIGHT) => Some(BubbleKey::Take),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Typed by the user (or a replayed held key), passed through to the app.
    Real,
    /// Swallowed while HOLDING; must be replayed (carries `up`).
    Held,
    /// The boundary key swallowed to start a correction.
    Boundary,
    /// Backspace swallowed to undo the last correction.
    Undo,
    /// Tab (or the chosen key) swallowed to take the suggestion on screen.
    Accept,
    /// Shift+Tab (or the chosen keys) swallowed: the highlight moved (`SUGGEST_PICK`).
    Cycle,
    /// Ctrl went down while a suggestion showed: take it down.
    Dismiss,
    /// Real key with Ctrl / left Alt / Win: a shortcut, model reset.
    Shortcut,
    /// A mouse button went down.
    Mouse,
    /// Our liveness probe came back.
    Probe,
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
    /// Caps Lock is down now (its auto-repeat does not toggle again).
    pub caps_held: bool,
}

impl Mods {
    pub fn shift(&self) -> bool {
        self.lshift || self.rshift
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
            // AltGr: the layout wants Ctrl+Alt
            set(VK_RMENU);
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
            // (a low-level hook sees the key before Windows toggles the light, so the OS state
            // read here would be the old one: flip ours on the first down)
            VK_CAPITAL => {
                if down && !self.caps_held {
                    self.caps = !self.caps;
                }
                self.caps_held = down;
            }
            _ => {}
        }
    }
    fn sync_from_os(&mut self) {
        unsafe {
            let down = |vk: VIRTUAL_KEY| (GetAsyncKeyState(vk.0 as i32) as u16) & 0x8000 != 0;
            self.lshift = down(VK_LSHIFT);
            self.rshift = down(VK_RSHIFT);
            self.lctrl = down(VK_LCONTROL);
            self.rctrl = down(VK_RCONTROL);
            self.lalt = down(VK_LMENU);
            self.ralt = down(VK_RMENU);
            self.lwin = down(VK_LWIN);
            self.rwin = down(VK_RWIN);
            self.caps = GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0;
            self.caps_held = down(VK_CAPITAL);
        }
    }
}

/// One event for the engine thread (48 bytes, no content beyond the decoded key).
#[derive(Clone, Copy, Debug)]
pub struct Ev {
    /// QPC ticks.
    pub t: i64,
    pub seq: u64,
    pub vk: u32,
    pub scan: u32,
    /// KBDLLHOOKSTRUCT flags (bit 0 = extended).
    pub flags: u32,
    pub up: bool,
    pub kind: Kind,
    /// ToUnicodeEx return (0 = nothing, <0 = dead key, n = n UTF-16 units), i32::MIN = not decoded.
    pub ret: i32,
    pub chars: [u16; 4],
    pub caps: bool,
    pub shift: bool,
    /// The foreground thread's layout the key was decoded with.
    pub hkl: isize,
    /// The foreground window when the key came (0 when not read): the engine checks it against
    /// the context snapshot, so a missed focus event can never make it correct the wrong window.
    pub fg: isize,
}

struct Local {
    mods: Mods,
    seq: u64,
    swallow_up: [u64; 4],
}

impl Local {
    fn set_swallow_up(&mut self, vk: u32) {
        let i = (vk as usize) & 0xff;
        self.swallow_up[i >> 6] |= 1u64 << (i & 63);
    }

    fn take_swallow_up(&mut self, vk: u32) -> bool {
        let i = (vk as usize) & 0xff;
        let bit = 1u64 << (i & 63);
        let had = self.swallow_up[i >> 6] & bit != 0;
        if had {
            self.swallow_up[i >> 6] &= !bit;
        }
        had
    }
}

thread_local! {
    static LOCAL: RefCell<Local> = const { RefCell::new(Local { mods: Mods { lshift: false, rshift: false, lctrl: false, rctrl: false, lalt: false, ralt: false, lwin: false, rwin: false, caps: false, caps_held: false }, seq: 0, swallow_up: [0; 4] }) };
}

static TX: OnceLock<Sender<Msg>> = OnceLock::new();

#[inline]
fn push(ev: Ev) {
    if let Some(tx) = TX.get() {
        STATS.queue_push();
        let _ = tx.send(Msg::Key(ev));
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
    matches!(VIRTUAL_KEY(vk as u16), VK_LSHIFT | VK_RSHIFT | VK_SHIFT | VK_LCONTROL | VK_RCONTROL | VK_CONTROL | VK_LMENU | VK_RMENU | VK_MENU | VK_LWIN | VK_RWIN | VK_CAPITAL)
}

/// The foreground thread's keyboard layout and the foreground window (a few microseconds).
#[inline]
fn foreground_hkl() -> (isize, isize) {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        (GetKeyboardLayout(tid).0 as isize, fg.0 as isize)
    }
}

unsafe extern "system" fn key_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code < 0 {
        return unsafe { CallNextHookEx(None, code, wp, lp) };
    }
    let t0 = qpc::now();
    let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
    let msg = wp.0 as u32;
    let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    let vk = k.vkCode;
    let extra = k.dwExtraInfo;
    let injected = k.flags.0 & LLKHF_INJECTED.0 != 0;
    let mut swallow = false;

    LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        l.seq += 1;
        let seq = l.seq;
        let mut ev = Ev { t: t0, seq, vk, scan: k.scanCode, flags: k.flags.0, up, kind: Kind::Real, ret: i32::MIN, chars: [0; 4], caps: l.mods.caps, shift: l.mods.shift(), hkl: 0, fg: 0 };

        // 1. our own injections and probes: never held, never decoded, never swallowed
        if injected && (extra == MARK_OURS || extra == MARK_PROBE) {
            if extra == MARK_PROBE && up {
                PROBES_SEEN.fetch_add(1, Ordering::Relaxed);
                ev.kind = Kind::Probe;
                push(ev);
            }
            return;
        }
        let replay = injected && extra == MARK_REPLAY;

        // 2. the up of a key we swallowed on the way down
        if up && l.take_swallow_up(vk) {
            swallow = true;
            return;
        }

        // 3. hold-and-replay: while a correction is in flight, real keys (ups too) are queued;
        //    replayed ones pass: they are the queue coming back
        if !replay && HOLDING.load(Ordering::Acquire) {
            let elapsed = qpc::ticks_to_us(t0 - HOLD_START.load(Ordering::Relaxed));
            if elapsed > HOLD_ABORT_US.load(Ordering::Relaxed) as f64 {
                HOLD_ABORTED.store(true, Ordering::Release);
                HOLDING.store(false, Ordering::Release);
                // (falls through: this key is a real key)
            } else {
                hold_lock();
                let mut still = HOLDING.load(Ordering::Acquire);
                if still {
                    // SAFETY: `HELD_BUF` and `HELD_LEN` are protected by `HOLD_LOCK`.
                    unsafe {
                        if HELD_LEN < HELD_CAP {
                            STATS.held_keys.fetch_add(1, Ordering::Relaxed);
                            ev.kind = Kind::Held;
                            HELD_BUF[HELD_LEN] = ev;
                            HELD_LEN += 1;
                        } else {
                            // full: stop holding as on a timeout (the key passes; never dropped)
                            HOLD_ABORTED.store(true, Ordering::Release);
                            HOLDING.store(false, Ordering::Release);
                            still = false;
                        }
                    }
                }
                hold_unlock();
                if still {
                    swallow = true;
                    return;
                }
                // the engine finished between our load and the lock: a real key
            }
        }

        l.mods.update(vk, !up);
        ev.caps = l.mods.caps;
        ev.shift = l.mods.shift();
        let is_altgr_ctrl = vk == VK_LCONTROL.0 as u32
            && (k.scanCode == 0x21D || unsafe { (GetAsyncKeyState(VK_RMENU.0 as i32) as u16) & 0x8000 != 0 });
        if !up
            && !is_altgr_ctrl
            && matches!(VIRTUAL_KEY(vk as u16), VK_LCONTROL | VK_RCONTROL | VK_CONTROL)
            && SUGGEST_SEQ.swap(u64::MAX, Ordering::AcqRel) != u64::MAX
        {
            // (a tap of Ctrl: the safe way to say "no" to a suggestion; the key passes)
            ev.kind = Kind::Dismiss;
            push(ev);
            return;
        }
        if up || is_mod(vk) {
            return;
        }
        let mods = l.mods;

        // 4. a real key down
        let prev_down = LAST_DOWN_SEQ.swap(seq, Ordering::AcqRel);
        let suggest = SUGGEST_SEQ.swap(u64::MAX, Ordering::AcqRel);
        if mods.shortcut() {
            ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);
            UNDO_ARMED.store(false, Ordering::Relaxed);
            ev.kind = Kind::Shortcut;
            push(ev);
            return;
        }
        let (hkl, fg) = foreground_hkl();
        ev.fg = fg;
        let ks = mods.key_state();
        let mut buf = [0u16; 4];
        let hkl_arg = if hkl == 0 { None } else { Some(HKL(hkl as *mut _)) };
        let r = unsafe { ToUnicodeEx(vk, k.scanCode, &ks, &mut buf, 0x4, hkl_arg) };
        ev.ret = r;
        ev.chars = buf;
        ev.hkl = hkl;
        let boundary = vk == VK_RETURN.0 as u32 || (r == 1 && char::from_u32(buf[0] as u32).is_some_and(is_boundary_char));
        let backspace = vk == VK_BACK.0 as u32;
        let undo_armed = UNDO_ARMED.swap(false, Ordering::AcqRel) && qpc::ticks_to_us(t0 - UNDO_ARMED_AT.load(Ordering::Relaxed)) <= UNDO_WINDOW_US;
        let st = HookState { armed_seq: ARMED_SEQ.load(Ordering::Acquire), last_char_seq: LAST_CHAR_SEQ.load(Ordering::Relaxed), undo_armed, holding: false };
        let bubble = if !replay && suggest != u64::MAX && suggest == prev_down {
            let (take, cycle) = suggest_keys();
            bubble_key(vk, mods.shift(), take, cycle)
        } else {
            None
        };
        match bubble {
            Some(dir @ (BubbleKey::Next | BubbleKey::Prev)) if SUGGEST_COUNT.load(Ordering::Acquire) >= 2 => {
                // (another word lights up; the suggestion stays armed for the key after this one)
                let n = SUGGEST_COUNT.load(Ordering::Acquire);
                let at = SUGGEST_PICK.load(Ordering::Acquire);
                let pick = if dir == BubbleKey::Next { (at + 1) % n } else { (at + n - 1) % n };
                SUGGEST_PICK.store(pick, Ordering::Release);
                SUGGEST_SEQ.store(seq, Ordering::Release);
                l.set_swallow_up(vk);
                ev.kind = Kind::Cycle;
                push(ev);
                swallow = true;
                return;
            }
            Some(BubbleKey::Take) => {
                // (the suggestion is for the very key before this one)
                l.set_swallow_up(vk);
                ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);
                start_hold(t0);
                ev.kind = Kind::Accept;
                push(ev);
                swallow = true;
                return;
            }
            _ => {}
        }
        match hook_verdict(&st, boundary, backspace, false, replay) {
            HookVerdict::SwallowBoundary => {
                l.set_swallow_up(vk);
                ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);
                start_hold(t0);
                ev.kind = Kind::Boundary;
                push(ev);
                swallow = true;
            }
            HookVerdict::SwallowUndo => {
                l.set_swallow_up(vk);
                start_hold(t0);
                ev.kind = Kind::Undo;
                push(ev);
                swallow = true;
            }
            _ => {
                // any other real key down disarms
                ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);
                if r != 0 {
                    LAST_CHAR_SEQ.store(seq, Ordering::Relaxed);
                }
                push(ev);
            }
        }
    });

    let dt = qpc::ticks_to_us(qpc::now() - t0);
    STATS.hook_callback(dt as u32);
    if swallow { LRESULT(1) } else { unsafe { CallNextHookEx(None, code, wp, lp) } }
}

/// The engine thread starts a hold itself (a sentence fix typed back between keys): real keys
/// typed meanwhile are queued as `Held` until `release_hold`.
pub fn begin_hold() {
    hold_lock();
    start_hold(qpc::now());
    hold_unlock();
}

fn start_hold(t0: i64) {
    HOLD_ABORTED.store(false, Ordering::Relaxed);
    HOLD_START.store(t0, Ordering::Relaxed);
    HOLDING.store(true, Ordering::Release);
}

const RI_MOUSE_DOWN_MASK: u16 = (RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN | RI_MOUSE_MIDDLE_BUTTON_DOWN | RI_MOUSE_BUTTON_4_DOWN | RI_MOUSE_BUTTON_5_DOWN) as u16;

unsafe extern "system" fn raw_mouse_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_INPUT {
        let mut raw = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let got = unsafe { GetRawInputData(HRAWINPUT(lp.0 as *mut _), RID_INPUT, Some(&mut raw as *mut _ as *mut _), &mut size, size_of::<RAWINPUTHEADER>() as u32) };
        if got != u32::MAX && raw.header.dwType == RIM_TYPEMOUSE.0 {
            let flags = unsafe { raw.data.mouse.Anonymous.Anonymous.usButtonFlags };
            if flags & RI_MOUSE_DOWN_MASK != 0 {
                SUGGEST_SEQ.store(u64::MAX, Ordering::Release);
                push(Ev { t: qpc::now(), seq: 0, vk: 0, scan: 0, flags: 0, up: false, kind: Kind::Mouse, ret: i32::MIN, chars: [0; 4], caps: false, shift: false, hkl: 0, fg: 0 });
            }
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

unsafe fn create_raw_mouse_window() -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let cls = w!("WinAutocorrectRawMouse");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(raw_mouse_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), cls, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(hinst.into()), None).ok()?;
        let dev = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd };
        if RegisterRawInputDevices(&[dev], size_of::<RAWINPUTDEVICE>() as u32).is_err() {
            let _ = DestroyWindow(hwnd);
            return None;
        }
        Some(hwnd)
    }
}

unsafe fn destroy_raw_mouse_window(hwnd: HWND) {
    unsafe {
        let dev = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default() };
        let _ = RegisterRawInputDevices(&[dev], size_of::<RAWINPUTDEVICE>() as u32);
        let _ = DestroyWindow(hwnd);
    }
}

// ---- the hook thread -------------------------------------------------------------------------

const WM_INSTALL: u32 = WM_APP + 1;
const WM_UNINSTALL: u32 = WM_APP + 2;

pub struct HookThread {
    tid: u32,
    installed: std::sync::Arc<AtomicBool>,
    /// result of the last install/uninstall request: 1 = ok, 2 = failed
    ack: std::sync::Arc<AtomicU8>,
}

/// Start the hook thread (not yet hooked). Events go to `tx` as `Msg::Key`.
pub fn start(tx: Sender<Msg>) -> HookThread {
    let _ = TX.set(tx);
    let installed = std::sync::Arc::new(AtomicBool::new(false));
    let ack = std::sync::Arc::new(AtomicU8::new(0));
    let (tx_tid, rx_tid) = std::sync::mpsc::channel::<u32>();
    let inst2 = installed.clone();
    let ack2 = ack.clone();
    std::thread::Builder::new()
        .name("ll-hook".into())
        .spawn(move || unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            LOCAL.with(|l| l.borrow_mut().mods.caps = GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0);
            let _ = tx_tid.send(GetCurrentThreadId());
            let mut hooks: Option<(HHOOK, Option<HWND>)> = None;
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                match msg.message {
                    WM_INSTALL => {
                        if hooks.is_none() {
                            LOCAL.with(|l| l.borrow_mut().mods.sync_from_os());
                            match SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), None, 0) {
                                Ok(h) => {
                                    let m = create_raw_mouse_window();
                                    hooks = Some((h, m));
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
                        let ok = match hooks.take() {
                            Some((h, m)) => {
                                if let Some(m) = m {
                                    destroy_raw_mouse_window(m);
                                }
                                UnhookWindowsHookEx(h).is_ok()
                            }
                            None => true,
                        };
                        HOLDING.store(false, Ordering::Release);
                        hold_lock();
                        HELD_LEN = 0;
                        hold_unlock();
                        ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);
                        UNDO_ARMED.store(false, Ordering::Relaxed);
                        SUGGEST_SEQ.store(u64::MAX, Ordering::Relaxed);
                        inst2.store(false, Ordering::Release);
                        ack2.store(if ok { 1 } else { 2 }, Ordering::Release);
                    }
                    _ => {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            if let Some((h, m)) = hooks {
                if let Some(m) = m {
                    destroy_raw_mouse_window(m);
                }
                let _ = UnhookWindowsHookEx(h);
            }
        })
        .expect("hook thread");
    let tid = rx_tid.recv().expect("hook thread id");
    HookThread { tid, installed, ack }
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
    /// Install both hooks (idempotent).
    pub fn install(&self) -> bool {
        self.request(WM_INSTALL)
    }
    pub fn uninstall(&self) -> bool {
        self.request(WM_UNINSTALL)
    }
    pub fn installed(&self) -> bool {
        self.installed.load(Ordering::Acquire)
    }
}

/// Arm the hook: the boundary after the key with this sequence number is swallowed.
pub fn arm(seq: u64) {
    ARMED_SEQ.store(seq, Ordering::Release);
}

pub fn disarm() {
    ARMED_SEQ.store(u64::MAX, Ordering::Release);
}

/// A suggestion was just typed after the Tab with this sequence number: the next boundary key
/// is swallowed (so punctuation can take the place of the space it added).
pub fn arm_after_take(seq: u64) {
    LAST_CHAR_SEQ.store(seq, Ordering::Release);
    ARMED_SEQ.store(seq, Ordering::Release);
}

/// A suggestion of `count` words shows for the key with this sequence number (`u64::MAX`:
/// none); the first is highlighted.
pub fn arm_suggest(seq: u64, count: usize) {
    SUGGEST_PICK.store(0, Ordering::Release);
    SUGGEST_COUNT.store(count.min(9) as u8, Ordering::Release);
    SUGGEST_SEQ.store(seq, Ordering::Release);
}

/// The suggestion armed for key `seq` now has `count` words (more joined it); the highlight
/// stays. Nothing when it is no longer armed.
pub fn extend_suggest(seq: u64, count: usize) {
    if SUGGEST_SEQ.load(Ordering::Acquire) == seq {
        SUGGEST_COUNT.store(count.min(9) as u8, Ordering::Release);
    }
}

/// A correction just stood: the very next Backspace undoes it.
pub fn arm_undo(on: bool) {
    UNDO_ARMED_AT.store(qpc::now(), Ordering::Relaxed);
    UNDO_ARMED.store(on, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bubble_keys_follow_the_settings() {
        let (tab, right, left, up, down) = (VK_TAB.0 as u32, VK_RIGHT.0 as u32, VK_LEFT.0 as u32, VK_UP.0 as u32, VK_DOWN.0 as u32);
        use BubbleKey::*;
        // the defaults: Tab takes, Shift+Tab moves on, arrows are arrows
        let (t, c) = (TakeKey::Tab, CycleKeys::ShiftTab);
        assert_eq!(bubble_key(tab, false, t, c), Some(Take));
        assert_eq!(bubble_key(tab, true, t, c), Some(Next));
        assert_eq!(bubble_key(right, false, t, c), None);
        assert_eq!(bubble_key(right, true, t, c), None);
        // Right arrow takes; Shift+arrows go both ways
        let (t, c) = (TakeKey::Right, CycleKeys::ShiftLeftRight);
        assert_eq!(bubble_key(tab, false, t, c), None);
        assert_eq!(bubble_key(tab, true, t, c), None);
        assert_eq!(bubble_key(right, false, t, c), Some(Take));
        assert_eq!(bubble_key(right, true, t, c), Some(Next));
        assert_eq!(bubble_key(left, true, t, c), Some(Prev));
        assert_eq!(bubble_key(left, false, t, c), None);
        let (t, c) = (TakeKey::TabOrRight, CycleKeys::ShiftUpDown);
        assert_eq!(bubble_key(tab, false, t, c), Some(Take));
        assert_eq!(bubble_key(right, false, t, c), Some(Take));
        assert_eq!(bubble_key(down, true, t, c), Some(Next));
        assert_eq!(bubble_key(up, true, t, c), Some(Prev));
        assert_eq!(bubble_key(down, false, t, c), None);
        assert_eq!(bubble_key(tab, true, TakeKey::Tab, CycleKeys::Off), None);
    }

    #[test]
    fn caps_lock_flips_once_per_press_whatever_the_repeat() {
        let mut m = Mods::default();
        let caps = VK_CAPITAL.0 as u32;
        m.update(caps, true);
        assert!(m.caps);
        // (held: auto-repeat downs do not toggle again)
        m.update(caps, true);
        m.update(caps, true);
        assert!(m.caps);
        m.update(caps, false);
        assert!(m.caps);
        m.update(caps, true);
        m.update(caps, false);
        assert!(!m.caps);
    }

    #[test]
    fn the_bubble_keys_survive_the_atomic() {
        for t in [TakeKey::Tab, TakeKey::Right, TakeKey::TabOrRight] {
            for c in [CycleKeys::ShiftTab, CycleKeys::ShiftLeftRight, CycleKeys::ShiftUpDown, CycleKeys::Off] {
                set_suggest_keys(t, c);
                assert_eq!(suggest_keys(), (t, c));
            }
        }
        set_suggest_keys(TakeKey::Tab, CycleKeys::ShiftTab);
    }
}
