//! WinAutocorrect M0 spike: what UI Automation and the caret APIs give per app, and the ghost overlay.
//!
//! ```text
//! context survey [--samples N] [--interval MS] [--per-process N] [--timeout MS]
//!     Passive: samples the focused element N times, then surveys every top-level window with
//!     ElementFromHandle (no focus change). Prints tables of counts and timings only.
//! context watch [--seconds N] [--no-overlay] [--timeout MS]
//!     One line per focus / caret change (process, tier, control, password, patterns, chars before
//!     the caret, visible words, caret source, timings) and the ghost overlay at the caret.
//! context overlay-test [--at X,Y] [--seconds N]
//!     Draws the ghost at a fixed screen point, to prove the window alone.
//! ```
//! Privacy: no text is ever printed or stored; only counts, lengths, rectangles and timings.

// a spike: measured fields that only the doc reads are fine
#![allow(dead_code)]

mod caret;
mod events;
mod overlay;
mod sys;
mod uia;
mod words;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::core::BOOL;
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::UI::WindowsAndMessaging::*;

use caret::{CaretRect, GuiInfo, caret_from_gui, caret_from_msaa, gui_thread_info};
use overlay::Overlay;
use sys::{process_name, rect_str, timed, top_windows, window_tid};
use uia::{Classification, TextRead, Uia, Warmth};

static STOP: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_ctrl(_: u32) -> BOOL {
    STOP.store(true, Ordering::Relaxed);
    BOOL(1)
}

struct Args {
    cmd: String,
    flags: BTreeMap<String, String>,
}

impl Args {
    fn parse() -> Args {
        let mut it = std::env::args().skip(1);
        let cmd = it.next().unwrap_or_else(|| "survey".into());
        let mut flags = BTreeMap::new();
        let mut it = it.peekable();
        while let Some(a) = it.next() {
            if let Some(k) = a.strip_prefix("--") {
                let v = match it.peek() {
                    Some(n) if !n.starts_with("--") => it.next().unwrap(),
                    _ => "true".into(),
                };
                flags.insert(k.to_string(), v);
            }
        }
        Args { cmd, flags }
    }
    fn num(&self, k: &str, d: u64) -> u64 {
        self.flags.get(k).and_then(|v| v.parse().ok()).unwrap_or(d)
    }
    fn has(&self, k: &str) -> bool {
        self.flags.contains_key(k)
    }
}

/// One full passive read of the focused element.
struct Snapshot {
    class: Option<Classification>,
    text: TextRead,
    caret: Option<CaretRect>,
    /// Which rungs answered: UIA / MSAA / GUI, with their times.
    msaa_ms: f64,
    msaa_hit: bool,
    gui: Option<GuiInfo>,
    gui_hit: bool,
    focus_ms: f64,
    total_ms: f64,
    cold: bool,
    error: Option<String>,
}

/// The caret ladder below UIA: OBJID_CARET on the focus/caret/foreground HWNDs, then GUITHREADINFO.
fn lower_rungs(gui: Option<&GuiInfo>, fg: HWND) -> (Option<CaretRect>, f64, bool, bool) {
    let mut msaa_ms = 0.0;
    let mut msaa_hit = false;
    let mut found = None;
    let mut tried: Vec<HWND> = Vec::new();
    let candidates = match gui {
        Some(g) => vec![g.hwnd_focus, g.hwnd_caret, fg],
        None => vec![fg],
    };
    for h in candidates {
        if h.is_invalid() || tried.contains(&h) {
            continue;
        }
        tried.push(h);
        let (r, t) = caret_from_msaa(h);
        msaa_ms += t;
        if let Some(r) = r {
            msaa_hit = true;
            found = Some(r);
            break;
        }
    }
    let gui_rect = gui.and_then(caret_from_gui);
    let gui_hit = gui_rect.is_some();
    (found.or(gui_rect), msaa_ms, msaa_hit, gui_hit)
}

fn snapshot(u: &Uia, warmth: &mut Warmth, want_visible: bool) -> Snapshot {
    let t0 = Instant::now();
    let fg = unsafe { GetForegroundWindow() };
    let gui = if fg.is_invalid() { None } else { gui_thread_info(window_tid(fg)) };
    let (el, focus_ms) = u.focused();
    let mut snap = Snapshot {
        class: None,
        text: TextRead::default(),
        caret: None,
        msaa_ms: 0.0,
        msaa_hit: false,
        gui,
        gui_hit: false,
        focus_ms,
        total_ms: 0.0,
        cold: false,
        error: None,
    };
    match el {
        Ok(el) => {
            let class = u.classify(&el, focus_ms);
            snap.cold = warmth.touch(class.pid);
            snap.text = u.read_text(&el, &class, want_visible);
            snap.class = Some(class);
        }
        Err(e) => snap.error = Some(format!("GetFocusedElement: {}", e.code())),
    }
    let (lower, msaa_ms, msaa_hit, gui_hit) = lower_rungs(gui.as_ref(), fg);
    snap.msaa_ms = msaa_ms;
    snap.msaa_hit = msaa_hit;
    snap.gui_hit = gui_hit;
    snap.caret = snap.text.caret_rect.or(lower);
    snap.total_ms = sys::ms(t0);
    snap
}

fn yn(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn opt_ms(x: f64) -> String {
    if x == 0.0 { "-".into() } else { format!("{x:.1}") }
}

fn line(prefix: &str, s: &Snapshot) -> String {
    let mut out = format!("{prefix:<6} ");
    match &s.class {
        Some(c) => {
            out += &format!(
                "{:<22} tier{}({}) {:<9} pw={:<3} ro={:<4} aria={}{}{} pats={:<16} fw={:<8} focusable={} ",
                c.process,
                c.tier,
                c.tier_why,
                c.control_name,
                yn(c.password),
                c.readonly.map(yn).unwrap_or("-"),
                if c.aria_role.is_empty() { "-" } else { &c.aria_role },
                if c.aria_readonly { "/readonly" } else { "" },
                if c.aria_multiline { "/multiline" } else { "" },
                c.patterns(),
                if c.framework.is_empty() { "-" } else { &c.framework },
                yn(c.focusable)
            );
        }
        None => out += &format!("{:<22} ", s.error.clone().unwrap_or_else(|| "no element".into())),
    }
    let t = &s.text;
    out += &format!(
        "before={} vis={} ",
        t.before_chars.map(|n| format!("{n}ch")).unwrap_or_else(|| "-".into()),
        t.visible.as_ref().map(|v| format!("{}w/{}u/{}r(hash {:.0}us)", v.words, v.unique, t.visible_ranges, v.hash_us)).unwrap_or_else(|| "-".into())
    );
    out += &format!(
        "caret={} ",
        s.caret.map(|c| format!("{}@({},{} {}x{})", c.source.short(), c.x, c.y, c.w, c.h)).unwrap_or_else(|| "none".into())
    );
    out += &format!(
        "[uia={} caret2={} msaa={} gui={}] ",
        t.caret_rect.map(|c| c.source.short()).unwrap_or("-"),
        t.caret_active.map(yn).unwrap_or("-"),
        yn(s.msaa_hit),
        yn(s.gui_hit)
    );
    out += &format!(
        "font={}/{} ",
        t.font_name.clone().unwrap_or_else(|| "-".into()),
        t.font_size.map(|f| format!("{f:.1}")).unwrap_or_else(|| "-".into())
    );
    out += &format!(
        "ms: focus={:.1} caret={} before={} rect={} font={} vis={} msaa={} gui={} total={:.1}",
        s.focus_ms,
        opt_ms(t.caret_range_ms),
        opt_ms(t.before_ms),
        opt_ms(t.caret_rect_ms),
        opt_ms(t.font_ms),
        opt_ms(t.visible_ms),
        opt_ms(s.msaa_ms),
        s.gui.map(|g| format!("{:.2}", g.ms)).unwrap_or_else(|| "-".into()),
        s.total_ms
    );
    if s.cold {
        out += " COLD";
    }
    if let Some(e) = &t.error {
        out += &format!(" err={e}");
    }
    out
}

fn make_uia(args: &Args, default_timeout: u32) -> Uia {
    let t = args.num("timeout", default_timeout as u64) as u32;
    match Uia::new(t, t) {
        Ok(u) => {
            println!("# UIA ready (CUIAutomation8); timeouts connection/transaction = {:?} ms; DPI aware = {}", u.timeouts, sys::set_dpi_aware_was());
            u
        }
        Err(e) => {
            eprintln!("UIA init failed: {e}");
            std::process::exit(2);
        }
    }
}

fn survey(args: &Args) {
    let u = make_uia(args, 3000);
    let samples = args.num("samples", 8);
    let interval = Duration::from_millis(args.num("interval", 400));
    let per_process = args.num("per-process", 2) as usize;
    let mut warmth = Warmth::default();

    println!("\n## A. Focused element, {samples} samples every {} ms (passive)\n", interval.as_millis());
    for i in 0..samples {
        let s = snapshot(&u, &mut warmth, true);
        println!("{}", line(&format!("s{i}"), &s));
        if STOP.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(interval);
    }

    println!("\n## B. Top-level windows via ElementFromHandle (no focus change), ≤{per_process} windows per process\n");
    let wins = top_windows(args.has("all"));
    let mut per: BTreeMap<String, usize> = BTreeMap::new();
    println!(
        "{:<22} {:<28} {:<9} | {:<6} {:<6} | {:<9} {:<8} {:<22} {:<7} {:<6} | {:<9} {:<9} | {:<22} | {:<6} {:<6} | {}",
        "process(hwnd)", "class", "fw(root)", "handle", "warm", "find", "warm", "found: ctl/fw/process", "pats", "pw", "visible", "warm", "words/uniq/ranges(hash)", "caret2", "rect", "objid-caret/gui-caret"
    );
    for w in wins {
        let n = per.entry(w.process.clone()).or_insert(0);
        if *n >= per_process {
            continue;
        }
        *n += 1;
        if STOP.load(Ordering::Relaxed) {
            return;
        }
        // cold
        let (root, handle_ms) = u.from_handle(w.hwnd);
        let Ok(root) = root else {
            println!("{:<22} {:<28} ElementFromHandle failed after {handle_ms:.1} ms", w.process, w.class);
            continue;
        };
        let root_class = u.classify(&root, handle_ms);
        let (found, find_ms) = u.find_text_element(&root);
        let mut found_class = None;
        let mut text = TextRead::default();
        if let Ok(f) = &found {
            let c = u.classify(f, find_ms);
            text = u.read_text(f, &c, true);
            found_class = Some(c);
        }
        // warm: three more rounds, keep the best
        let mut warm_handle = f64::MAX;
        let mut warm_find = f64::MAX;
        let mut warm_vis = f64::MAX;
        for _ in 0..3 {
            let (r, t) = u.from_handle(w.hwnd);
            warm_handle = warm_handle.min(t);
            if let Ok(r) = r {
                let (f, t) = u.find_text_element(&r);
                warm_find = warm_find.min(t);
                if let (Ok(f), Some(c)) = (f, &found_class) {
                    let tr = u.read_text(&f, c, true);
                    if tr.visible.is_some() {
                        warm_vis = warm_vis.min(tr.visible_ms);
                    }
                }
            }
        }
        let fmt_warm = |x: f64| if x == f64::MAX { "-".to_string() } else { format!("{x:.1}") };
        // the lower rungs, passively, on this window's thread
        let gui = gui_thread_info(window_tid(w.hwnd));
        let (msaa, _, msaa_hit, gui_hit) = lower_rungs(gui.as_ref(), w.hwnd);
        let _ = msaa;
        let found_s = match &found_class {
            Some(c) => format!("{}/{}/{}", c.control_name, if c.framework.is_empty() { "-" } else { &c.framework }, c.process),
            None => match &found {
                // UIA_E_TIMEOUT = 0x80131505; a null result (nothing matched) comes back as an
                // empty error (code 0) or E_POINTER
                Err(e) if e.code().0 as u32 == 0x8013_1505 => "timeout".into(),
                Err(e) if e.code().0 == 0 || e.code().0 as u32 == 0x8000_4003 => "none".into(),
                Err(e) => format!("err {}", e.code()),
                _ => "none".into(),
            },
        };
        println!(
            "{:<22} {:<28} {:<9} | {:<6.1} {:<6} | {:<9.1} {:<8} {:<22} {:<7} {:<6} | {:<9} {:<9} | {:<22} | {:<6} {:<6} | {}/{}",
            format!("{}({:x}){}{}", w.process, w.hwnd.0 as usize, if w.iconic { "*min" } else { "" }, if w.hidden { "*hid" } else { "" }),
            w.class.chars().take(28).collect::<String>(),
            if root_class.framework.is_empty() { "-" } else { &root_class.framework },
            handle_ms,
            fmt_warm(warm_handle),
            find_ms,
            fmt_warm(warm_find),
            found_s,
            found_class.as_ref().map(|c| c.patterns()).unwrap_or_else(|| "-".into()),
            found_class.as_ref().map(|c| yn(c.password).to_string()).unwrap_or_else(|| "-".into()),
            opt_ms(text.visible_ms),
            fmt_warm(warm_vis),
            text.visible.as_ref().map(|v| format!("{}/{}/{}({:.0}us)", v.words, v.unique, text.visible_ranges, v.hash_us)).unwrap_or_else(|| if text.caret_from == "skipped" { "skipped".into() } else { "-".into() }),
            text.caret_active.map(yn).unwrap_or("-"),
            text.caret_rect.map(|c| c.source.short()).unwrap_or("-"),
            yn(msaa_hit),
            yn(gui_hit),
        );
        if let Some(e) = &text.error {
            println!("{:<22}   note: {e}", "");
        }
        if text.visible.is_some() || text.doc_ms > 0.0 {
            println!(
                "{:<22}   visible: GetVisibleRanges alone={} ms, per-range GetText total={} ms; merged one GetText={} ms → {} ; DocumentRange.GetText(20k)={} ms → {} ch",
                "",
                opt_ms(text.visible_ranges_ms),
                opt_ms(text.visible_ms),
                opt_ms(text.merged_ms),
                text.visible_merged.as_ref().map(|v| format!("{}w/{}u", v.words, v.unique)).unwrap_or_else(|| "-".into()),
                opt_ms(text.doc_ms),
                text.doc_chars.map(|n| n.to_string()).unwrap_or_else(|| "-".into()),
            );
        }
        println!(
            "{:<22}   root: {} rect={} title_len={} ; found rect={} hwnd={:x} focusable={} enabled={} ro={}",
            "",
            root_class.control_name,
            rect_str(&w.rect),
            w.title_len,
            found_class.as_ref().map(|c| rect_str(&c.rect)).unwrap_or_else(|| "-".into()),
            found_class.as_ref().map(|c| c.hwnd.0 as usize).unwrap_or(0),
            found_class.as_ref().map(|c| yn(c.focusable)).unwrap_or("-"),
            found_class.as_ref().map(|c| yn(c.enabled)).unwrap_or("-"),
            found_class.as_ref().and_then(|c| c.readonly.map(yn)).unwrap_or("-"),
        );
        if let Some(c) = &found_class {
            println!(
                "{:<22}   found: tier{} ({}) aria={}{}{} localized=\"{}\" class=\"{}\"",
                "",
                c.tier,
                c.tier_why,
                if c.aria_role.is_empty() { "-" } else { &c.aria_role },
                if c.aria_readonly { "/readonly" } else { "" },
                if c.aria_multiline { "/multiline" } else { "" },
                c.localized,
                c.class
            );
        }
    }
}

fn pump() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn watch(args: &Args) {
    let u = make_uia(args, 1000);
    let seconds = args.num("seconds", 0);
    let deadline = (seconds > 0).then(|| Instant::now() + Duration::from_secs(seconds));
    let overlay = (!args.has("no-overlay")).then(Overlay::start);
    let Some((_hooks, rx)) = events::install() else {
        eprintln!("SetWinEventHook failed");
        return;
    };
    println!("# watch: hooks on EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_FOCUS, EVENT_OBJECT_LOCATIONCHANGE(OBJID_CARET); overlay={}; Ctrl+C to stop", overlay.is_some());
    let mut warmth = Warmth::default();
    let start = Instant::now();
    let show = |ov: &Option<Overlay>, s: &Snapshot| {
        if let Some(ov) = ov {
            match (&s.caret, &s.class) {
                (Some(c), Some(cl)) if cl.tier >= 1 && !cl.no_text() => {
                    let dpi = if cl.hwnd.is_invalid() { 96 } else { unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(cl.hwnd) }.max(96) };
                    let px = s.text.font_size.map(|pt| (pt * dpi as f64 / 72.0).round() as i32).filter(|p| *p >= 6);
                    ov.show(c.x + c.w, c.y, c.h, px, s.text.font_name.clone());
                }
                _ => ov.hide(),
            }
        }
    };
    let stamp = |s: &Snapshot, kind: &str| {
        println!("[{:>7.3}s] {}", start.elapsed().as_secs_f64(), line(kind, s));
    };
    let s = snapshot(&u, &mut warmth, true);
    stamp(&s, "start");
    show(&overlay, &s);
    let mut last_full = Instant::now();
    let mut last_caret_line = Instant::now() - Duration::from_secs(1);
    let mut pending_full: Option<Instant> = None;
    let mut pending_caret = false;
    let mut last_rect: Option<CaretRect> = s.caret;
    let mut last_poll = Instant::now();
    loop {
        if STOP.load(Ordering::Relaxed) || deadline.is_some_and(|d| Instant::now() >= d) {
            break;
        }
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(None, 20, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
        pump();
        while let Ok(ev) = rx.try_recv() {
            match ev.kind {
                events::Kind::Foreground | events::Kind::Focus => pending_full = Some(ev.at),
                events::Kind::Caret => pending_caret = true,
            }
        }
        let now = Instant::now();
        // focus bursts settle for 30 ms before one full read
        if let Some(at) = pending_full {
            if now.duration_since(at) >= Duration::from_millis(30) {
                pending_full = None;
                pending_caret = false;
                let s = snapshot(&u, &mut warmth, true);
                stamp(&s, "focus");
                show(&overlay, &s);
                last_rect = s.caret;
                last_full = now;
                continue;
            }
        }
        // caret moves: a light read (no visible text), at most every 60 ms; a silent poll every 500 ms
        let poll = now.duration_since(last_poll) >= Duration::from_millis(500);
        if (pending_caret && now.duration_since(last_caret_line) >= Duration::from_millis(60)) || poll {
            let was_event = pending_caret;
            pending_caret = false;
            last_poll = now;
            let s = snapshot(&u, &mut warmth, false);
            let moved = s.caret != last_rect;
            if was_event || moved {
                stamp(&s, if was_event { "caret" } else { "poll" });
                last_caret_line = now;
            }
            show(&overlay, &s);
            last_rect = s.caret;
        }
        let _ = last_full;
    }
    if let Some(ov) = overlay {
        ov.hide();
        drop(ov);
    }
    println!(
        "# watch: stopped after {:.1}s; WinEvent callbacks delivered in total (incl. cursor/window moves we ignore): {}",
        start.elapsed().as_secs_f64(),
        events::RAW.load(Ordering::Relaxed)
    );
}

fn overlay_test(args: &Args) {
    let at = args.flags.get("at").cloned().unwrap_or_else(|| "200,200".into());
    let mut it = at.split(',').map(|v| v.trim().parse::<i32>().unwrap_or(200));
    let (x, y) = (it.next().unwrap_or(200), it.next().unwrap_or(200));
    let seconds = args.num("seconds", 3);
    let ov = Overlay::start();
    println!("# overlay-test: ghost at ({x},{y}) for {seconds}s, caret height 20 → font {} px", overlay::font_px_from_caret(20));
    // a few screen pixels along the text's middle line, before the ghost is shown
    let probe = |px: i32, py: i32| -> Vec<u32> {
        unsafe {
            let dc = windows::Win32::Graphics::Gdi::GetDC(None);
            let v: Vec<u32> = (0..12).map(|i| windows::Win32::Graphics::Gdi::GetPixel(dc, px + 6 + i * 8, py + 10).0).collect();
            windows::Win32::Graphics::Gdi::ReleaseDC(None, dc);
            v
        }
    };
    let fg = unsafe { GetForegroundWindow() };
    let focus_before = gui_thread_info(window_tid(fg)).map(|g| g.hwnd_focus.0 as isize).unwrap_or(0);
    let before = probe(x, y);
    ov.show(x, y, 20, None, None);
    std::thread::sleep(Duration::from_millis(300));
    let after = probe(x, y);
    let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    let (hwnd, gx, gy, gw, gh, visible) = *ov.state.lock().unwrap();
    let ghost = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        let ex = GetWindowLongPtrW(ghost, GWL_EXSTYLE) as u32;
        let want = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0;
        println!(
            "# overlay-test: hwnd={:x} visible={} IsWindowVisible={} rect=({gx},{gy} {gw}x{gh}) exstyle=0x{ex:x} has_all_required={} ",
            hwnd,
            visible,
            IsWindowVisible(ghost).as_bool(),
            ex & want == want
        );
        let under = WindowFromPoint(windows::Win32::Foundation::POINT { x: gx + gw / 2, y: gy + gh / 2 });
        println!(
            "# overlay-test: WindowFromPoint(centre) = {:x} ({}), is the ghost: {} → click-through {}",
            under.0 as usize,
            process_name(sys::window_pid(under)),
            yn(under == ghost),
            if under == ghost { "FAILED" } else { "ok" }
        );
        println!("# overlay-test: screen pixels changed under the text: {changed}/12 → {}", if changed > 0 { "drawn on screen" } else { "NOT visible on screen" });
        let focus_after = gui_thread_info(window_tid(GetForegroundWindow())).map(|g| g.hwnd_focus.0 as isize).unwrap_or(0);
        println!("# overlay-test: focus HWND unchanged: {} ; foreground unchanged: {}", yn(focus_before == focus_after), yn(fg == GetForegroundWindow()));
    }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(seconds) && !STOP.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
    // move it once to prove UpdateLayeredWindow repositioning, with a host font
    let pre_move = probe(x + 40, y + 34);
    ov.show(x + 40, y + 30, 28, None, Some("Consolas".into()));
    std::thread::sleep(Duration::from_millis(400));
    let post_move = probe(x + 40, y + 34);
    let moved_changed = pre_move.iter().zip(&post_move).filter(|(a, b)| a != b).count();
    let (_, gx2, gy2, gw2, gh2, _) = *ov.state.lock().unwrap();
    println!("# overlay-test: moved; new rect=({gx2},{gy2} {gw2}x{gh2}) with Consolas @ caret h=28; pixels changed at the new place: {moved_changed}/12");
    ov.hide();
    std::thread::sleep(Duration::from_millis(150));
    let (_, _, _, _, _, visible) = *ov.state.lock().unwrap();
    println!("# overlay-test: hidden: visible={visible}");
    drop(ov);
    println!("# overlay-test: done; foreground window afterwards = {}", process_name(sys::window_pid(unsafe { GetForegroundWindow() })));
}

fn main() {
    sys::set_dpi_aware();
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(on_ctrl), true);
    }
    let args = Args::parse();
    let fg_before = unsafe { GetForegroundWindow() };
    println!("# context spike {} ; foreground at start = {} ; pid {}", args.cmd, process_name(sys::window_pid(fg_before)), std::process::id());
    match args.cmd.as_str() {
        "survey" => survey(&args),
        "watch" => watch(&args),
        "overlay-test" => overlay_test(&args),
        other => {
            eprintln!("unknown command {other}; use survey | watch | overlay-test");
            std::process::exit(1);
        }
    }
    let fg_after = unsafe { GetForegroundWindow() };
    println!("# foreground unchanged by us: {} ({})", yn(fg_before == fg_after), process_name(sys::window_pid(fg_after)));
    let _ = timed(|| ());
}
