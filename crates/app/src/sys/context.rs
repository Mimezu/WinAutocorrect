//! The context thread (M2 plan "Context thread"): a COM MTA thread with out-of-context
//! `SetWinEventHook`s for foreground and focus changes (spikes/context/src/events.rs). Each
//! change (coalesced over 30 ms) publishes a `Snapshot`: the process behind the window first
//! (product name, exe, class, elevation, the per-app rule), and only then, when the rule
//! allows, the UIA tier and password check. A game in front never sees a UIA call (WoW stalls
//! each one 50-270 ms, M0-context §3). The verify step (text before the caret, compared with
//! the word the machine is correcting) runs here too, on request, off the key path.
//! WoW under "Correct via link" (docs/WOW-LINK.md) is tier 3: no UIA either; the verify step
//! grabs the addon's 22 × 2 px strip (`sys/wowcap.rs`) ~35 ms after the letter and decodes it
//! (`wowlink.rs`) against the hash of the machine's own last token.
//! Privacy: the window title is read for the per-app rules only; field text is compared and
//! dropped; nothing of either is logged.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use engine::FieldKind;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, IUIAutomationElement, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::apps::{self, AppId};
use crate::core::{Cmd, CtxCmd, Shared, Snapshot, Verify};
use crate::sys::process;
use crate::sys::uia::{Classification, Uia};
use crate::sys::wowcap::Grabber;
use crate::wowlink::{self, Check};
use crate::{log, vlog};

/// Posted by the engine thread: commands wait in `Shared::ctx_cmds`.
pub const WM_CTX_CMD: u32 = WM_APP + 5;
// (thread timers: with no window, `SetTimer` ignores the ID asked for and returns its own;
// passing that ID back re-arms the same timer. So the live IDs are kept here, 0 = none.)
static TIMER_SNAPSHOT: AtomicUsize = AtomicUsize::new(0);
static TIMER_RETRY: AtomicUsize = AtomicUsize::new(0);
static TIMER_VERIFY: AtomicUsize = AtomicUsize::new(0);
/// Focus/foreground events since the last snapshot (verbose log only).
static EVENT_COUNT: AtomicU32 = AtomicU32::new(0);

/// Arm (or re-arm) a thread timer kept in `slot`.
fn arm(slot: &AtomicUsize, ms: u32) {
    let id = unsafe { SetTimer(None, slot.load(Ordering::Relaxed), ms, None) };
    slot.store(id, Ordering::Relaxed);
}

/// Stop the thread timer in `slot`.
fn disarm(slot: &AtomicUsize) {
    let id = slot.swap(0, Ordering::Relaxed);
    if id != 0 {
        unsafe {
            let _ = KillTimer(None, id);
        }
    }
}
/// Focus bursts are coalesced over this long (M0-context §4.8).
const COALESCE_MS: u32 = 30;
/// Chromium's tree can be empty for ~100 ms after first contact: one re-query.
const RETRY_MS: u32 = 120;
/// A read-only element this soon after a text field in the same window may be a flicker.
const FLICKER_WINDOW: Duration = Duration::from_secs(3);

/// Whether a read-only Chromium element right after a text field of the same window is
/// worth a second look before it is believed (the editor re-rendering, not the user leaving).
fn read_only_flicker(tier: u8, framework: &str, editable_at: Option<(u32, isize, Instant)>, at: (u32, isize), now: Instant) -> bool {
    tier == 0 && framework == "Chrome" && editable_at.is_some_and(|(p, h, t)| (p, h) == at && now.saturating_duration_since(t) < FLICKER_WINDOW)
}
/// Characters read before the caret for the verify step.
const BEFORE_N: i32 = 200;

static EVENTS: std::sync::OnceLock<Sender<u32>> = std::sync::OnceLock::new();

unsafe extern "system" fn win_event(_hook: HWINEVENTHOOK, event: u32, _hwnd: HWND, _idobject: i32, _idchild: i32, _tid: u32, _time: u32) {
    if event == EVENT_SYSTEM_FOREGROUND || event == EVENT_OBJECT_FOCUS {
        // (a burst of focus events becomes one snapshot, taken COALESCE_MS after the burst's
        // first event: the timer is never pushed back, so a steady stream of events can't
        // starve the snapshot)
        EVENT_COUNT.fetch_add(1, Ordering::Relaxed);
        if TIMER_SNAPSHOT.load(Ordering::Relaxed) == 0 {
            arm(&TIMER_SNAPSHOT, COALESCE_MS);
        }
        if let Some(tx) = EVENTS.get() {
            let _ = tx.send(event);
        }
    }
}

struct Hooks(Vec<HWINEVENTHOOK>);

impl Drop for Hooks {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

fn install_hooks() -> Option<Hooks> {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let mut hooks = Vec::new();
    unsafe {
        for (lo, hi) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS)] {
            let h = SetWinEventHook(lo, hi, None, Some(win_event), 0, 0, flags);
            if h.is_invalid() {
                return None;
            }
            hooks.push(h);
        }
    }
    Some(Hooks(hooks))
}

struct Ctx {
    shared: Arc<Shared>,
    uia: Option<Uia>,
    /// pid -> (exe name, product name); evicted when it grows
    names: HashMap<u32, (String, String, bool)>,
    /// The focused element of the last snapshot (its patterns stay live).
    focused: Option<(IUIAutomationElement, Classification)>,
    /// pids we already re-queried once after a cold "not a text field".
    retried: Option<(u32, isize)>,
    /// The last time a text field (tier 1+) was published, and in which (pid, window).
    editable_at: Option<(u32, isize, Instant)>,
    events: Receiver<u32>,
    last_product_warn: Option<Instant>,
    /// The WoW window of the last tier-3 snapshot (0 = none): the strip is read there only.
    link_hwnd: isize,
    /// The screen grabber for the strip, made at the first link verify.
    grabber: Option<Grabber>,
    /// Said once per session.
    link_seen: bool,
    acf_seen: bool,
    /// Non-blocking verify request waiting for `TIMER_VERIFY` (command + retry attempt).
    pending_verify: Option<(CtxCmd, u8)>,
}

/// Start the context thread. Returns its thread id (for `WM_CTX_CMD`).
pub fn start(shared: Arc<Shared>) -> u32 {
    let (tx_tid, rx_tid) = channel::<u32>();
    std::thread::Builder::new()
        .name("context".into())
        .spawn(move || unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            let tid = GetCurrentThreadId();
            shared.ctx_tid.store(tid, Ordering::Release);
            let _ = tx_tid.send(tid);
            let (etx, erx) = channel::<u32>();
            let _ = EVENTS.set(etx);
            let uia = match Uia::new(1000, 3000) {
                Ok(u) => {
                    log!("context: UIA ready (timeouts {:?})", u.timeouts);
                    Some(u)
                }
                Err(e) => {
                    log!("context: UIA unavailable ({e}); every field is blind");
                    None
                }
            };
            let _hooks = install_hooks();
            if _hooks.is_none() {
                log!("context: SetWinEventHook failed; focus changes will not be seen");
            }
            let mut ctx = Ctx { shared, uia, names: HashMap::new(), focused: None, retried: None, editable_at: None, events: erx, last_product_warn: None, link_hwnd: 0, grabber: None, link_seen: false, acf_seen: false, pending_verify: None };
            ctx.snapshot(false);
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                match msg.message {
                    WM_TIMER if msg.wParam.0 != 0 && msg.wParam.0 == TIMER_SNAPSHOT.load(Ordering::Relaxed) => {
                        disarm(&TIMER_SNAPSHOT);
                        while ctx.events.try_recv().is_ok() {}
                        let n = EVENT_COUNT.swap(0, Ordering::Relaxed);
                        if n > 20 {
                            vlog!("context: {n} focus events in one burst");
                        }
                        ctx.snapshot(false);
                    }
                    WM_TIMER if msg.wParam.0 != 0 && msg.wParam.0 == TIMER_RETRY.load(Ordering::Relaxed) => {
                        disarm(&TIMER_RETRY);
                        ctx.snapshot(true);
                    }
                    WM_TIMER if msg.wParam.0 != 0 && msg.wParam.0 == TIMER_VERIFY.load(Ordering::Relaxed) => {
                        disarm(&TIMER_VERIFY);
                        ctx.run_pending_verify();
                    }
                    WM_CTX_CMD => ctx.commands(),
                    _ => {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        })
        .expect("context thread");
    rx_tid.recv().unwrap_or(0)
}

impl Ctx {
    fn commands(&mut self) {
        // (only the newest verify request matters: the older words are gone)
        let mut verify: Option<CtxCmd> = None;
        let mut refresh = false;
        {
            let mut q = self.shared.ctx_cmds.lock().unwrap_or_else(|e| e.into_inner());
            while let Some(c) = q.pop_front() {
                match c {
                    CtxCmd::Refresh => refresh = true,
                    v => verify = Some(v),
                }
            }
        }
        if refresh {
            self.snapshot(false);
        }
        match verify {
            Some(cmd @ CtxCmd::Verify { .. }) => {
                self.pending_verify = Some((cmd, 0));
                arm(&TIMER_VERIFY, 15);
            }
            Some(cmd @ CtxCmd::VerifyLink { .. }) => {
                self.pending_verify = Some((cmd, 0));
                arm(&TIMER_VERIFY, 12);
            }
            _ => {}
        }
    }

    fn run_pending_verify(&mut self) {
        let Some((cmd, attempt)) = self.pending_verify.take() else { return };
        match cmd {
            CtxCmd::Verify { seq, word } => self.verify(seq, &word),
            CtxCmd::VerifyLink { seq, hash12, len } if !self.verify_link(seq, hash12, len) && attempt == 0 => {
                // Strip lagged behind fast typing: retry once 20 ms later (total ~32 ms).
                self.pending_verify = Some((CtxCmd::VerifyLink { seq, hash12, len }, 1));
                arm(&TIMER_VERIFY, 20);
            }
            _ => {}
        }
    }

    /// WoW (tier 3): read the addon's strip and say whether it shows a chat or text box, the
    /// cursor at its end, no command, and our last token (and length when known). Strict: any
    /// doubt is "no link" and the correction is skipped (docs/WOW-LINK.md "How the app uses it").
    /// Returns true if `Check::Ok` was published.
    fn verify_link(&mut self, seq: u64, hash12: u16, len: Option<usize>) -> bool {
        let t0 = Instant::now();
        let hwnd = HWND(self.link_hwnd as *mut _);
        let grabber = self.grabber.get_or_insert_with(Grabber::strip);
        let (w, h) = (grabber.w, grabber.h);
        let decoded = match grabber.grab_strip(hwnd) {
            Ok(px) => wowlink::decode(px, w, h),
            Err(e) => {
                vlog!("context: wow link grab: {e}");
                Err(wowlink::Invalid::NoHeader)
            }
        };
        if let Ok(link) = &decoded {
            if !self.link_seen {
                self.link_seen = true;
                log!("wow link: strip seen (focus {:?})", link.focus);
            }
            if link.autocorrect_forever && !self.acf_seen {
                self.acf_seen = true;
                log!("wow link: {}", crate::core::ACF_NOTE);
                self.shared.status.lock().unwrap_or_else(|e| e.into_inner()).acf_seen = true;
                self.shared.refresh_tray();
            }
        }
        let check = wowlink::check(decoded, hash12, len);
        vlog!("context: wow link seq {seq}: {check:?} ({}) in {:.1} ms", match &decoded { Ok(l) => format!("focus {:?}, cursor at end {}, command {}, len {}", l.focus, l.cursor_at_end, l.command, l.len_mod64), Err(e) => e.to_string() }, t0.elapsed().as_secs_f64() * 1e3);
        let ok = check == Check::Ok;
        *self.shared.verify.lock().unwrap_or_else(|e| e.into_inner()) = Some(Verify { seq, ok, no_link: check == Check::NoLink });
        ok
    }

    /// Read the text before the caret and say whether it ends with the word (or with a prefix
    /// of it: the app may not have inserted the last letter yet).
    fn verify(&mut self, seq: u64, word: &str) {
        let Some(uia) = &self.uia else { return };
        let Some((el, class)) = &self.focused else { return };
        let t0 = Instant::now();
        let ok = match uia.text_before_caret(el, class, BEFORE_N) {
            Some(text) => {
                let text = text.replace('\r', "");
                let tail: String = text.chars().rev().take_while(|c| crate::typing::is_word_char(*c)).collect::<Vec<_>>().into_iter().rev().collect();
                text.ends_with(word) || (!tail.is_empty() && word.starts_with(&tail))
            }
            None => true,
        };
        vlog!("context: verify seq {seq} ok={ok} in {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        *self.shared.verify.lock().unwrap_or_else(|e| e.into_inner()) = Some(Verify { seq, ok, no_link: false });
    }

    fn identity(&mut self, pid: u32) -> (String, String, bool) {
        if let Some(v) = self.names.get(&pid) {
            return v.clone();
        }
        if self.names.len() > 64 {
            self.names.clear();
        }
        let (exe, product, elevated) = match process::image_path(pid) {
            Some(path) => {
                let exe = process::file_name(&path);
                let product = process::product_name(&path).unwrap_or_default();
                let elevated = process::is_elevated(pid).unwrap_or(true);
                (exe, product, elevated)
            }
            // (cannot be opened: elevated or protected; our hook cannot inject there)
            None => (String::new(), String::new(), true),
        };
        self.names.insert(pid, (exe.clone(), product.clone(), elevated));
        (exe, product, elevated)
    }

    fn snapshot(&mut self, retry: bool) {
        let t0 = Instant::now();
        let hwnd = unsafe { GetForegroundWindow() };
        let mut snap = Snapshot::default();
        if hwnd.0.is_null() {
            self.publish(snap, t0);
            return;
        }
        let (pid, tid) = process::window_pid_tid(hwnd);
        snap.hwnd = hwnd.0 as isize;
        snap.pid = pid;
        snap.hkl = unsafe { GetKeyboardLayout(tid).0 as isize };
        if pid == std::process::id() {
            snap.tier = 0;
            self.publish(snap, t0);
            return;
        }
        let (exe, product, elevated) = self.identity(pid);
        let product = apps::specific_product(&product).to_string();
        let class = process::class_name(hwnd);
        let title = process::window_title(hwnd);
        let id = AppId { product: &product, exe: &exe, class: &class, title: &title };
        snap.app_key = apps::app_key(&id);
        snap.product = product.clone();
        snap.exe = exe.clone();
        snap.class = class.clone();
        snap.elevated = elevated;
        let resolved = {
            let s = self.shared.settings.lock().unwrap_or_else(|e| e.into_inner());
            apps::resolve(&s.rules, &self.shared.defaults, &id)
        };
        snap.mode = resolved.mode;
        snap.kind = resolved.kind;
        snap.user_rule = resolved.user_rule;
        snap.unhook = resolved.unhook();
        snap.field = resolved.field;
        if elevated {
            snap.mode = apps::Mode::Off;
            snap.tier = 0;
            self.focused = None;
            self.publish(snap, t0);
            return;
        }
        if snap.mode.via_link() {
            // (WoW under "Correct via link": decided by process, no UIA call ever; the addon's
            // strip is the field check, read at each armed correction)
            snap.tier = 3;
            snap.tier_why = "wow link";
            snap.field = FieldKind::Chat;
            self.focused = None;
            self.link_hwnd = snap.hwnd;
            self.publish(snap, t0);
            return;
        }
        self.link_hwnd = 0;
        if !snap.mode.corrects() {
            // (games, password managers, terminals: decided by process, no UIA call)
            snap.tier = 0;
            self.focused = None;
            self.publish(snap, t0);
            return;
        }
        let Some(uia) = &self.uia else {
            snap.tier = 0;
            self.publish(snap, t0);
            return;
        };
        let (el, fetch_ms) = uia.focused();
        match el {
            Ok(el) => {
                let class = uia.classify(&el, fetch_ms);
                if !retry && read_only_flicker(class.tier, &class.framework, self.editable_at, (pid, snap.hwnd), Instant::now()) {
                    // (a Chromium page moves focus to its read-only document for a moment
                    // while its editor re-renders (Antigravity, every few keys): keep the text
                    // field and look again shortly; still there then, it is real)
                    vlog!("context: {} read-only flicker ({}), looking again in {RETRY_MS} ms", snap.app_key, class.tier_why);
                    arm(&TIMER_RETRY, RETRY_MS);
                    return;
                }
                snap.tier = class.tier;
                snap.tier_why = class.tier_why;
                snap.password = class.password;
                if class.password {
                    snap.field = FieldKind::Password;
                } else if class.url_bar(&snap.exe) {
                    snap.field = FieldKind::UrlBar;
                }
                if class.tier == 1 && !class.password {
                    // the caret at the start of an empty field: the first word starts a sentence
                    snap.before_empty = uia.text_before_caret(&el, &class, 8).map(|t| t.trim().is_empty());
                }
                let cold = class.tier == 0 && !retry && self.retried != Some((pid, snap.hwnd)) && (class.framework == "Chrome" || class.control == 0);
                self.focused = Some((el, class));
                if cold {
                    self.retried = Some((pid, snap.hwnd));
                    arm(&TIMER_RETRY, RETRY_MS);
                }
            }
            Err(e) => {
                snap.tier = 0;
                snap.tier_why = "no focused element";
                self.focused = None;
                vlog!("context: GetFocusedElement failed ({})", e.code());
                if !retry && self.retried != Some((pid, snap.hwnd)) {
                    self.retried = Some((pid, snap.hwnd));
                    arm(&TIMER_RETRY, RETRY_MS);
                }
            }
        }
        self.publish(snap, t0);
    }

    fn publish(&mut self, snap: Snapshot, t0: Instant) {
        if snap.tier >= 1 {
            self.editable_at = Some((snap.pid, snap.hwnd, Instant::now()));
        } else if self.editable_at.is_some_and(|(p, h, _)| p != snap.pid || h != snap.hwnd) {
            self.editable_at = None;
        }
        if snap.product.is_empty() && !snap.exe.is_empty() && self.last_product_warn.is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
            self.last_product_warn = Some(Instant::now());
            vlog!("context: no product name for {}", snap.exe);
        }
        vlog!("context: {} tier {} ({}) mode {:?} field {:?}{}{} in {:.1} ms", if snap.app_key.is_empty() { "-" } else { &snap.app_key }, snap.tier, snap.tier_why, snap.mode, snap.field, if snap.unhook { " unhook" } else { "" }, if snap.elevated { " elevated" } else { "" }, t0.elapsed().as_secs_f64() * 1e3);
        *self.shared.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(snap);
        self.shared.send(Cmd::Snapshot);
    }
}

#[cfg(test)]
mod flicker_tests {
    use super::*;

    #[test]
    fn a_read_only_chromium_document_right_after_its_text_field_gets_a_second_look() {
        let t = Instant::now();
        let seen = Some((7, 42, t));
        assert!(read_only_flicker(0, "Chrome", seen, (7, 42), t + Duration::from_millis(300)));
        // a text field is never doubted, nor a non-Chromium app
        assert!(!read_only_flicker(1, "Chrome", seen, (7, 42), t));
        assert!(!read_only_flicker(0, "Win32", seen, (7, 42), t));
        // another window, another process, or long after: believed at once
        assert!(!read_only_flicker(0, "Chrome", seen, (7, 43), t));
        assert!(!read_only_flicker(0, "Chrome", seen, (8, 42), t));
        assert!(!read_only_flicker(0, "Chrome", seen, (7, 42), t + FLICKER_WINDOW));
        assert!(!read_only_flicker(0, "Chrome", None, (7, 42), t));
    }
}
