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
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, CloseHandle, HANDLE, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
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

static TX: OnceLock<Mutex<(Sender<Offer>, isize)>> = OnceLock::new();
/// What is on screen with Tab armed: (seq, words).
static SHOWN: Mutex<Option<(u64, Vec<String>)>> = Mutex::new(None);

/// The pause before a bubble appears (none when one is already up).
const DELAY: Duration = Duration::from_millis(120);
const IDLE: Duration = Duration::from_secs(4);

/// Offer suggestions for the key `seq` (the thread starts on first use).
pub fn offer(seq: u64, words: Vec<String>) {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel();
        let ev = unsafe { CreateEventW(None, false, false, None).map(|h| h.0 as isize).unwrap_or(0) };
        let _ = std::thread::Builder::new().name("bubble".into()).spawn(move || run(rx, ev));
        Mutex::new((tx, ev))
    });
    if let Ok(tx) = tx.lock() {
        let _ = tx.0.send(Offer { seq, words });
        if tx.1 != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(tx.1 as *mut _));
            }
        }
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

struct Painter {
    mdc: HDC,
    px: i32,
    f_word: HFONT,
    f_hint: HFONT,
    mask_bmp: HBITMAP,
    mask_bits: *mut u8,
    mask_w: i32,
    mask_h: i32,
}

impl Painter {
    unsafe fn new() -> Self {
        unsafe {
            let screen = GetDC(None);
            let mdc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            Painter {
                mdc,
                px: 0,
                f_word: HFONT::default(),
                f_hint: HFONT::default(),
                mask_bmp: HBITMAP::default(),
                mask_bits: std::ptr::null_mut(),
                mask_w: 0,
                mask_h: 0,
            }
        }
    }

    unsafe fn ensure_fonts(&mut self, px: i32) {
        if self.px == px && !self.f_word.0.is_null() {
            return;
        }
        unsafe {
            if !self.f_word.0.is_null() {
                let _ = DeleteObject(self.f_word.into());
            }
            if !self.f_hint.0.is_null() {
                let _ = DeleteObject(self.f_hint.into());
            }
            let font = |p: i32, weight: i32| {
                CreateFontW(
                    -p,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    w!("Segoe UI"),
                )
            };
            self.f_word = font(px, 600);
            self.f_hint = font((px as f32 * 0.78).round() as i32, 400);
            self.px = px;
        }
    }

    unsafe fn ensure_mask(&mut self, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        if self.mask_w == w && self.mask_h == h && !self.mask_bits.is_null() {
            return true;
        }
        unsafe {
            if !self.mask_bmp.0.is_null() {
                let _ = DeleteObject(self.mask_bmp.into());
                self.mask_bmp = HBITMAP::default();
                self.mask_bits = std::ptr::null_mut();
            }
            if let Some((bmp, bits)) = Card::dib(self.mdc, w, h) {
                self.mask_bmp = bmp;
                self.mask_bits = bits;
                self.mask_w = w;
                self.mask_h = h;
                true
            } else {
                false
            }
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        unsafe {
            if !self.f_word.0.is_null() {
                let _ = DeleteObject(self.f_word.into());
            }
            if !self.f_hint.0.is_null() {
                let _ = DeleteObject(self.f_hint.into());
            }
            if !self.mask_bmp.0.is_null() {
                let _ = DeleteObject(self.mask_bmp.into());
            }
            if !self.mdc.0.is_null() {
                let _ = DeleteDC(self.mdc);
            }
        }
    }
}

/// Draw the words on the card: the highlighted one in the accent, the others and the hint dimmer.
unsafe fn paint(painter: &mut Painter, card: &mut Card, words: &[String], pick: usize, px: i32) -> Option<(i32, i32)> {
    unsafe {
        painter.ensure_fonts(px);
        let mdc = painter.mdc;
        let (f_word, f_hint) = (painter.f_word, painter.f_hint);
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
        if card.resize(w, h) && painter.ensure_mask(w, h) {
            let mold = SelectObject(mdc, painter.mask_bmp.into());
            let len = (w * h * 4) as usize;
            std::slice::from_raw_parts_mut(painter.mask_bits, len).fill(0);
            SetBkMode(mdc, TRANSPARENT);
            for (px0, t, accent, small) in &pieces {
                SelectObject(mdc, if *small { f_hint } else { f_word }.into());
                SetTextColor(mdc, COLORREF(if *accent { 0x0000_00FF } else { 0x0000_FF00 }));
                let y = if *small { vpad + (th - hh) / 2 } else { vpad };
                let _ = TextOutW(mdc, *px0, y, t);
            }
            let _ = GdiFlush();
            let m = std::slice::from_raw_parts(painter.mask_bits, len);
            let o = std::slice::from_raw_parts_mut(card.bits, len);
            let r = (px as f32 * 0.4) as i32;
            for y in 0..h {
                let y_in = y >= r && y < h - r;
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    let (fill, edge) = if y_in && x >= r && x < w - r {
                        (1.0, 0.0)
                    } else {
                        card_shape(rounded_dist(x, y, w, h, r))
                    };
                    let p4 = compose(fill, edge, m[i + 2] as f32 / 255.0, m[i + 1] as f32 / 255.0, ACCENT);
                    o[i..i + 4].copy_from_slice(&p4);
                }
            }
            SelectObject(mdc, mold);
            Some((w, h))
        } else {
            None
        }
    }
}

fn run(rx: Receiver<Offer>, ev_raw: isize) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let Some(mut card) = (unsafe { Card::new(w!("WinAutocorrectBubble"), w!("WinAutocorrect suggestions")) }) else {
        if ev_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(ev_raw as *mut _));
            }
        }
        return;
    };
    let mut painter = unsafe { Painter::new() };
    let mut uia: Option<crate::sys::uia::Uia> = None;
    let mut uia_tried = false;
    let mut last_uia_caret: Option<(isize, (i32, i32, i32), Instant)> = None;
    let mut pending: Option<(Instant, Offer)> = None;
    let mut shown_at = Instant::now();
    // (what is on screen, to draw again when the highlight moves)
    let mut on_screen: Option<(Vec<String>, i32, i32, i32)> = None;
    let ev = HANDLE(ev_raw as *mut _);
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
        let wait_ms = wait.as_millis().min((u32::MAX - 1) as u128) as u32;
        if ev_raw != 0 {
            let handles = [ev];
            unsafe {
                let _ = MsgWaitForMultipleObjects(Some(&handles), false, wait_ms, QS_ALLINPUT);
            }
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        } else {
            std::thread::sleep(wait.min(Duration::from_millis(50)));
        }
        match rx.try_recv() {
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
                        if unsafe { paint(&mut painter, &mut card, words, pick, *px) }.is_some() {
                            unsafe { card.put(*x, *y, 1.0) };
                        }
                        shown_at = Instant::now();
                    }
                    continue;
                }
                if !o.words.is_empty() {
                    if hook::LAST_DOWN_SEQ.load(Ordering::Acquire) != o.seq {
                        // (late, for a key the user has typed past: that key's own offer or
                        // hide is on its way; the card and its keys stay as they are)
                        continue;
                    }
                    let same_key = SHOWN.lock().ok().is_some_and(|s| s.as_ref().is_some_and(|(seq, _)| *seq == o.seq));
                    if same_key
                        && card.visible
                        && let Some((_, x, y, px)) = on_screen.clone()
                    {
                        // (more words for the key on screen, the sentence model's after the
                        // dictionary's: they join the card in place; the highlight and the
                        // armed keys stay)
                        let n = o.words.len();
                        let pick = (hook::SUGGEST_PICK.load(Ordering::Acquire) as usize).min(n - 1);
                        if unsafe { paint(&mut painter, &mut card, &o.words, pick, px) }.is_some() {
                            unsafe { card.put(x, y, 1.0) };
                        }
                        on_screen = Some((o.words.clone(), x, y, px));
                        if let Ok(mut s) = SHOWN.lock() {
                            *s = Some((o.seq, o.words));
                        }
                        hook::extend_suggest(o.seq, n);
                        shown_at = Instant::now();
                        continue;
                    }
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
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => break,
        }
        if pending.as_ref().is_some_and(|(due, _)| Instant::now() >= *due) {
            let (_, o) = pending.take().expect("checked");
            // (a key since the offer: a newer offer is on its way)
            if hook::LAST_DOWN_SEQ.load(Ordering::Acquire) != o.seq {
                continue;
            }
            let mut caret = caret_gui();
            if caret.is_none() {
                let fg = unsafe { GetForegroundWindow().0 as isize };
                if card.visible
                    && let Some((saved_fg, rect, when)) = last_uia_caret
                    && saved_fg == fg
                    && fg != 0
                    && when.elapsed() < Duration::from_millis(400)
                {
                    caret = Some(rect);
                } else {
                    if uia.is_none() && !uia_tried {
                        uia_tried = true;
                        uia = crate::sys::uia::Uia::new(200, 300).ok();
                    }
                    if let Some(u) = &uia
                        && let (Ok(el), ms) = u.focused()
                    {
                        let class = u.classify(&el, ms);
                        caret = u.caret_rect(&el, &class);
                        if let Some(rect) = caret {
                            last_uia_caret = Some((fg, rect, Instant::now()));
                        }
                    }
                }
            }
            let Some(caret) = caret else {
                unsafe { card.hide() };
                continue;
            };
            let (area, scale) = monitor_at(caret.0, caret.2);
            let px = (14.0 * scale).round() as i32;
            if let Some((w, h)) = unsafe { paint(&mut painter, &mut card, &o.words, 0, px) } {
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
