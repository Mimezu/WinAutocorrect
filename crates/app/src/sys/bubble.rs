//! The suggestion bubble: a small card under the caret with up to three words, the highlighted
//! one in the accent ("school · schools · scholar   Tab · Shift+Tab next"). Tab takes the
//! highlighted word (the first at first), Shift+Tab moves the highlight (wrapping; the keys are
//! settings: → can take, Shift+← → or Shift+↑ ↓ can move both ways), a tap of
//! Ctrl, Esc, any other key, a click, a focus change or 4 s idle make it go. The notice's card (`notice.rs`): layered,
//! click-through, topmost, never takes focus, on a thread of its own.
//! The engine thread offers words for the key it just handled (`offer`); the card shows after a
//! short pause (at once when it is already up), and only then is Tab armed in the hook, for
//! that very key: a key typed meanwhile means Tab passes through as Tab.
//! Caret: GetGUIThreadInfo, else UI Automation (the character before the caret); none found,
//! no bubble. Never shown in games (the engine thread decides).
//! Pure parts (tested): the placement. Doc: docs/APP.md §13.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::settings::{CycleKeys, TakeKey};
use crate::sys::hook;
use crate::sys::notice::{ACCENT, Card, card_shape, compose, rounded_dist};

/// Words offered for the key with this hook sequence number (empty: hide); `seq` = u64::MAX
/// with no words: redraw the card on screen (the highlight moved).
struct Offer {
    seq: u64,
    words: Vec<String>,
}

const REDRAW: u64 = u64::MAX;

static TX: OnceLock<Mutex<Sender<Offer>>> = OnceLock::new();
/// What is on screen with Tab armed: (seq, words).
static SHOWN: Mutex<Option<(u64, Vec<String>)>> = Mutex::new(None);

/// The pause before a bubble appears (none when one is already up).
const DELAY: Duration = Duration::from_millis(120);
const IDLE: Duration = Duration::from_secs(4);

/// Offer suggestions for the key `seq` (the thread starts on first use).
pub fn offer(seq: u64, words: Vec<String>) {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("bubble".into()).spawn(move || run(rx));
        Mutex::new(tx)
    });
    if let Ok(tx) = tx.lock() {
        let _ = tx.send(Offer { seq, words });
    }
}

/// The highlight moved (Shift+Tab): draw the card again.
pub fn redraw() {
    if TX.get().is_some() {
        offer(REDRAW, vec![]);
    }
}

/// Take the bubble down (cheap when none is up).
pub fn hide() {
    if TX.get().is_some() {
        offer(0, vec![]);
    }
}

/// The words on screen, Tab armed for key `seq`: (seq, words).
pub fn shown() -> Option<(u64, Vec<String>)> {
    SHOWN.lock().ok()?.clone()
}

fn disarm() {
    hook::arm_suggest(u64::MAX, 0);
    if let Ok(mut s) = SHOWN.lock() {
        *s = None;
    }
}

/// Where the card goes: under the caret, or above it when there is no room below; kept on the
/// monitor's work area.
fn place(caret: (i32, i32, i32), size: (i32, i32), area: RECT, gap: i32) -> (i32, i32) {
    let (left, top, bottom) = caret;
    let (w, h) = size;
    let x = left.min(area.right - w).max(area.left);
    let y = if bottom + gap + h <= area.bottom { bottom + gap } else { (top - gap - h).max(area.top) };
    (x, y)
}

/// The caret of the foreground window: (left, top, bottom), physical pixels.
fn caret_gui() -> Option<(i32, i32, i32)> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gi = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(tid, &mut gi).ok()?;
        if gi.hwndCaret.0.is_null() || gi.rcCaret.bottom <= gi.rcCaret.top {
            return None;
        }
        let mut a = POINT { x: gi.rcCaret.left, y: gi.rcCaret.top };
        let mut b = POINT { x: gi.rcCaret.right, y: gi.rcCaret.bottom };
        if !ClientToScreen(gi.hwndCaret, &mut a).as_bool() || !ClientToScreen(gi.hwndCaret, &mut b).as_bool() {
            return None;
        }
        Some((a.x, a.y, b.y))
    }
}

/// The work area and scale of the monitor at a point.
fn monitor_at(x: i32, y: i32) -> (RECT, f32) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcWork, dx.max(48) as f32 / 96.0)
    }
}

/// The keys under the words, as chosen in the settings: "Tab · Shift+Tab next".
fn hint((take, cycle): (TakeKey, CycleKeys), words: usize) -> String {
    let take = match take {
        TakeKey::Tab => "Tab",
        TakeKey::Right => "→",
        TakeKey::TabOrRight => "Tab or →",
    };
    let cycle = match cycle {
        CycleKeys::ShiftTab => "Shift+Tab next",
        CycleKeys::ShiftLeftRight => "Shift+← →",
        CycleKeys::ShiftUpDown => "Shift+↑ ↓",
        CycleKeys::Off => "",
    };
    if words >= 2 && !cycle.is_empty() { format!("{take} · {cycle}") } else { take.to_string() }
}

/// Draw the words on the card: the highlighted one in the accent, the others and the hint dimmer.
unsafe fn paint(card: &mut Card, words: &[String], pick: usize, px: i32) -> Option<(i32, i32)> {
    unsafe {
        let font = |p: i32, weight: i32| CreateFontW(-p, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32, w!("Segoe UI"));
        let (f_word, f_hint) = (font(px, 600), font((px as f32 * 0.78).round() as i32, 400));
        let screen = GetDC(None);
        let mdc = CreateCompatibleDC(Some(screen));
        ReleaseDC(None, screen);
        let measure = |f: HFONT, t: &[u16]| {
            SelectObject(mdc, f.into());
            let mut ext = SIZE::default();
            let _ = GetTextExtentPoint32W(mdc, t, &mut ext);
            (ext.cx, ext.cy)
        };
        let texts: Vec<Vec<u16>> = words.iter().map(|w| w.encode_utf16().collect()).collect();
        let dot: Vec<u16> = "·".encode_utf16().collect();
        let hint: Vec<u16> = hint(hook::suggest_keys(), words.len()).encode_utf16().collect();
        let pad = (px as f32 * 0.7).round() as i32;
        let vpad = (px as f32 * 0.35).round() as i32;
        let gap = (px as f32 * 0.55).round() as i32;
        // (x offsets of each piece: words, dots between them, the hint)
        let mut x = pad;
        let mut pieces: Vec<(i32, &[u16], bool, bool)> = vec![]; // (x, text, accent, small)
        let mut th = 0;
        for (i, t) in texts.iter().enumerate() {
            if i > 0 {
                let (dw, _) = measure(f_word, &dot);
                pieces.push((x + gap, dot.as_slice(), false, false));
                x += 2 * gap + dw;
            }
            let (tw, h) = measure(f_word, t);
            th = th.max(h);
            pieces.push((x, t.as_slice(), i == pick, false));
            x += tw;
        }
        let (hw, hh) = measure(f_hint, &hint);
        pieces.push((x + 2 * gap, hint.as_slice(), false, true));
        x += 2 * gap + hw;
        let (w, h) = (x + pad, th + 2 * vpad);
        let ok = card.resize(w, h);
        let mask = Card::dib(mdc, w, h);
        let out = if let (true, Some((mbmp, mbits))) = (ok, mask) {
            let mold = SelectObject(mdc, mbmp.into());
            let len = (w * h * 4) as usize;
            std::slice::from_raw_parts_mut(mbits, len).fill(0);
            SetBkMode(mdc, TRANSPARENT);
            for (px0, t, accent, small) in &pieces {
                SelectObject(mdc, if *small { f_hint } else { f_word }.into());
                SetTextColor(mdc, COLORREF(if *accent { 0x0000_00FF } else { 0x0000_FF00 }));
                let y = if *small { vpad + (th - hh) / 2 } else { vpad };
                let _ = TextOutW(mdc, *px0, y, t);
            }
            let _ = GdiFlush();
            let m = std::slice::from_raw_parts(mbits, len);
            let o = std::slice::from_raw_parts_mut(card.bits, len);
            let r = (px as f32 * 0.4) as i32;
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    let (fill, edge) = card_shape(rounded_dist(x, y, w, h, r));
                    let p4 = compose(fill, edge, m[i + 2] as f32 / 255.0, m[i + 1] as f32 / 255.0, ACCENT);
                    o[i..i + 4].copy_from_slice(&p4);
                }
            }
            SelectObject(mdc, mold);
            let _ = DeleteObject(mbmp.into());
            Some((w, h))
        } else {
            None
        };
        let _ = DeleteDC(mdc);
        let _ = DeleteObject(f_word.into());
        let _ = DeleteObject(f_hint.into());
        out
    }
}

fn run(rx: Receiver<Offer>) {
    let Some(mut card) = (unsafe { Card::new(w!("WinAutocorrectBubble"), w!("WinAutocorrect suggestions")) }) else { return };
    let mut uia: Option<crate::sys::uia::Uia> = None;
    let mut uia_tried = false;
    let mut pending: Option<(Instant, Offer)> = None;
    let mut shown_at = Instant::now();
    // (what is on screen, to draw again when the highlight moves)
    let mut on_screen: Option<(Vec<String>, i32, i32, i32)> = None;
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let wait = match &pending {
            Some((due, _)) => due.saturating_duration_since(Instant::now()),
            None if card.visible => Duration::from_millis(500),
            None => Duration::from_secs(3600),
        };
        match rx.recv_timeout(wait) {
            Ok(mut o) => {
                while let Ok(newer) = rx.try_recv() {
                    o = newer;
                }
                if o.seq == REDRAW && o.words.is_empty() {
                    // (Shift+Tab: same words, same place, the highlight moved; still armed)
                    if let Some((words, x, y, px)) = &on_screen
                        && card.visible
                    {
                        let pick = hook::SUGGEST_PICK.load(Ordering::Acquire) as usize;
                        if unsafe { paint(&mut card, words, pick, *px) }.is_some() {
                            unsafe { card.put(*x, *y, 1.0) };
                        }
                        shown_at = Instant::now();
                    }
                    continue;
                }
                // (whatever comes next, the words on screen are no longer the ones to take)
                disarm();
                on_screen = None;
                if o.words.is_empty() {
                    unsafe { card.hide() };
                    pending = None;
                } else {
                    let delay = if card.visible { Duration::ZERO } else { DELAY };
                    pending = Some((Instant::now() + delay, o));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if pending.as_ref().is_some_and(|(due, _)| Instant::now() >= *due) {
            let (_, o) = pending.take().expect("checked");
            // (a key since the offer: a newer offer is on its way)
            if hook::LAST_DOWN_SEQ.load(Ordering::Acquire) != o.seq {
                continue;
            }
            let mut caret = caret_gui();
            if caret.is_none() {
                if uia.is_none() && !uia_tried {
                    uia_tried = true;
                    uia = crate::sys::uia::Uia::new(200, 300).ok();
                }
                if let Some(u) = &uia
                    && let (Ok(el), ms) = u.focused()
                {
                    let class = u.classify(&el, ms);
                    caret = u.caret_rect(&el, &class);
                }
            }
            let Some(caret) = caret else {
                unsafe { card.hide() };
                continue;
            };
            let (area, scale) = monitor_at(caret.0, caret.2);
            let px = (14.0 * scale).round() as i32;
            if let Some((w, h)) = unsafe { paint(&mut card, &o.words, 0, px) } {
                let (x, y) = place(caret, (w, h), area, (4.0 * scale).round() as i32);
                // (the key may have come while we drew: then no Tab)
                if hook::LAST_DOWN_SEQ.load(Ordering::Acquire) != o.seq {
                    continue;
                }
                unsafe { card.put(x, y, 1.0) };
                let n = o.words.len();
                on_screen = Some((o.words.clone(), x, y, px));
                if let Ok(mut s) = SHOWN.lock() {
                    *s = Some((o.seq, o.words));
                }
                hook::arm_suggest(o.seq, n);
                shown_at = Instant::now();
            }
        }
        if card.visible && pending.is_none() && shown_at.elapsed() > IDLE {
            disarm();
            unsafe { card.hide() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bubble_goes_under_the_caret_or_above_it_and_stays_on_screen() {
        let area = RECT { left: 0, top: 0, right: 1000, bottom: 800 };
        assert_eq!(place((100, 200, 220), (150, 30), area, 4), (100, 224));
        // no room below: above
        assert_eq!(place((100, 760, 780), (150, 30), area, 4), (100, 726));
        // the right edge
        assert_eq!(place((950, 200, 220), (150, 30), area, 4), (850, 224));
    }

    #[test]
    fn the_hint_names_the_chosen_keys() {
        assert_eq!(hint((TakeKey::Tab, CycleKeys::ShiftTab), 3), "Tab · Shift+Tab next");
        assert_eq!(hint((TakeKey::Tab, CycleKeys::ShiftTab), 1), "Tab");
        assert_eq!(hint((TakeKey::Right, CycleKeys::ShiftUpDown), 2), "→ · Shift+↑ ↓");
        assert_eq!(hint((TakeKey::TabOrRight, CycleKeys::Off), 3), "Tab or →");
    }
}
