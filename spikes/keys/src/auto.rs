//! The automated runs against the spike's own EDIT window.
//!
//! Every run is resumable: finished matrix modes and finished trials are saved under
//! `results/state/`, so a run that had to stop (another window took the foreground) continues
//! where it was on the next invocation. `--fresh` throws the saved state away.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::decode::{KeyPress, Layout};
use crate::engine::{self, SharedRef};
use crate::hook::{self, HookThread, MARK_PROBE, MARK_TEST};
use crate::inject;
use crate::qpc;
use crate::testwin::TestWin;

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

pub struct Ctx {
    pub win: TestWin,
    pub hook: HookThread,
    pub sh: SharedRef,
    pub rng: Rng,
    pub out: String,
}

#[macro_export]
macro_rules! out {
    ($ctx:expr, $($arg:tt)*) => {{
        let s = format!($($arg)*);
        println!("{}", s);
        $ctx.out.push_str(&s);
        $ctx.out.push('\n');
    }};
}

#[derive(Debug)]
pub struct Stop(pub String);

pub static FG_WAITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// "hwnd, class, process" of the current foreground window, for stop messages.
pub fn window_desc() -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId};
    unsafe {
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
        let mut cls = [0u16; 128];
        let n = GetClassNameW(fg, &mut cls);
        let class = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
        let mut name = String::from("?");
        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(h, PROCESS_NAME_FORMAT(0), windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok() {
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                name = full.rsplit('\\').next().unwrap_or(&full).to_string();
            }
            let _ = CloseHandle(h);
        }
        format!("hwnd {:#x}, class \"{}\", thread {}, process {} (pid {})", fg.0 as isize, class, tid, name, pid)
    }
}

impl Ctx {
    /// Every SendInput of the automated runs goes through here: foreground check first.
    pub fn send(&self, inputs: &[INPUT]) -> Result<u32, Stop> {
        if !self.win.is_foreground() {
            // an activation transition shows GetForegroundWindow() == NULL for a moment; give it
            // 300 ms to settle on our window, otherwise stop
            let t0 = Instant::now();
            while !self.win.is_foreground() && t0.elapsed() < Duration::from_millis(300) {
                std::thread::sleep(Duration::from_millis(10));
            }
            FG_WAITS.fetch_add(1, Ordering::Relaxed);
            if !self.win.is_foreground() {
                return Err(Stop(format!("foreground window is not ours ({}): run stopped", window_desc())));
            }
        }
        Ok(inject::send(inputs))
    }

    /// Press one key (with its modifiers) as scan-code events, marked as test typing.
    pub fn press(&self, kp: KeyPress, hkl: isize, gap_ms: u64) -> Result<(), Stop> {
        let ev = inject::press_events(kp, hkl, MARK_TEST);
        // modifiers down a little before the key, up a little after, like a hand does
        let n = ev.len();
        if n == 2 {
            self.send(&ev)?;
        } else {
            let (mods_down, rest) = ev.split_at((n - 2) / 2);
            let (key, mods_up) = rest.split_at(2);
            self.send(mods_down)?;
            std::thread::sleep(Duration::from_millis(3));
            self.send(key)?;
            std::thread::sleep(Duration::from_millis(3));
            self.send(mods_up)?;
        }
        std::thread::sleep(Duration::from_millis(gap_ms));
        Ok(())
    }

    pub fn type_keys(&self, keys: &[KeyPress], hkl: isize, gap_ms: u64) -> Result<(), Stop> {
        for &k in keys {
            self.press(k, hkl, gap_ms)?;
        }
        Ok(())
    }

    pub fn type_keys_rand(&mut self, keys: &[KeyPress], hkl: isize, lo: u64, hi: u64) -> Result<(), Stop> {
        for &k in keys {
            let g = self.rng.range(lo, hi);
            self.press(k, hkl, g)?;
        }
        Ok(())
    }

    pub fn settle(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    pub fn begin_case(&self) {
        self.win.clear();
        self.sh.lock().unwrap().reset_trial();
        hook::ARMED_SEQ.store(u64::MAX, Ordering::Relaxed);
        hook::UNDO_ARMED.store(false, Ordering::Relaxed);
    }

    pub fn decoded(&self) -> String {
        self.sh.lock().unwrap().decoded.clone()
    }
}

fn show(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            ' ' => o.push('␠'),
            '\u{8}' => o.push('⌫'),
            '\r' | '\n' => o.push('⏎'),
            '|' => o.push_str("\\|"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\x{:02x}", c as u32)),
            c => o.push(c),
        }
    }
    if o.is_empty() { "∅".into() } else { o }
}

fn key_name(kp: KeyPress, lay: &Layout) -> String {
    let mut s = String::new();
    if kp.altgr {
        s.push_str("AltGr+");
    }
    if kp.shift {
        s.push_str("Shift+");
    }
    let plain = lay.chars.iter().find(|(_, k)| k.vk == kp.vk && !k.shift && !k.altgr).map(|(c, _)| *c);
    let dead = lay.dead.iter().find(|d| d.key.vk == kp.vk && !d.key.shift && !d.key.altgr).map(|d| d.ch);
    match (plain, dead) {
        (Some(' '), _) => s.push_str("Space"),
        (Some(c), _) => s.push(c),
        (None, Some(d)) => s.push(d),
        _ => s.push_str(&format!("vk{:02X}", kp.vk)),
    }
    s
}

// ---- saved state ---------------------------------------------------------------------------------

fn state_dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("results").join("state");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn clear_state() {
    let _ = std::fs::remove_dir_all(state_dir());
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{:02x}", b)).collect()
}

fn unhex(h: &str) -> String {
    let bytes: Vec<u8> = (0..h.len() / 2).filter_map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok()).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn slug(label: &str) -> String {
    label.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect()
}

fn load_mode(label: &str, mode: usize, n: usize) -> Option<Vec<(String, String)>> {
    let p = state_dir().join(format!("matrix-{}-mode{}.tsv", slug(label), mode));
    let s = std::fs::read_to_string(p).ok()?;
    let v: Vec<(String, String)> = s.lines().filter_map(|l| l.split_once('\t').map(|(a, b)| (unhex(a), unhex(b)))).collect();
    (v.len() == n).then_some(v)
}

fn save_mode(label: &str, mode: usize, v: &[(String, String)]) {
    let p = state_dir().join(format!("matrix-{}-mode{}.tsv", slug(label), mode));
    let s: String = v.iter().map(|(a, b)| format!("{}\t{}\n", hex(a), hex(b))).collect();
    let _ = std::fs::write(p, s);
}

fn append_line(name: &str, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(state_dir().join(name)) {
        let _ = writeln!(f, "{}", line);
    }
}

fn read_lines(name: &str) -> Vec<String> {
    std::fs::read_to_string(state_dir().join(name)).map(|s| s.lines().map(|l| l.to_string()).collect()).unwrap_or_default()
}

// ---- 1. dead-key matrix -----------------------------------------------------------------------

struct Case {
    name: String,
    keys: Vec<KeyPress>,
}

fn build_cases(lay: &Layout, ctx: &mut Ctx) -> Vec<Case> {
    let mut cases = vec![];
    let space = KeyPress { vk: VK_SPACE.0, shift: false, altgr: false };
    // one entry per distinct dead character, simplest key first
    let mut deads: Vec<&crate::decode::DeadKey> = vec![];
    for d in &lay.dead {
        if !deads.iter().any(|x| x.ch == d.ch) {
            deads.push(d);
        }
    }
    let bases = "aeiouycnAEIOUYCN";
    for d in &deads {
        for b in bases.chars() {
            if let Some(k) = lay.keys_for(b) {
                cases.push(Case { name: format!("{} {}", d.ch, b), keys: [vec![d.key], k].concat() });
            }
        }
        cases.push(Case { name: format!("{} Space", d.ch), keys: vec![d.key, space] });
        for b in ['t', 's'] {
            if let Some(k) = lay.keys_for(b) {
                cases.push(Case { name: format!("{} {}", d.ch, b), keys: [vec![d.key], k].concat() });
            }
        }
        cases.push(Case { name: format!("{} {}", d.ch, d.ch), keys: vec![d.key, d.key] });
        if let Some(o) = deads.iter().find(|x| x.ch != d.ch) {
            cases.push(Case { name: format!("{} {}", d.ch, o.ch), keys: vec![d.key, o.key] });
        }
    }
    // AltGr characters
    for c in "éáíóúçñüöäß€œ«»¿¡".chars() {
        if let Some(&k) = lay.chars.get(&c) {
            if k.altgr {
                cases.push(Case { name: format!("AltGr {} ({})", key_name(KeyPress { altgr: false, shift: false, ..k }, lay), c), keys: vec![k] });
            }
        }
    }
    // words as the user types them on this layout
    for w in ["don't", "l'été", "ça", "naïve", "où", "Ê"] {
        let mut keys = vec![];
        let mut ok = true;
        for c in w.chars() {
            match lay.keys_for(c) {
                Some(k) => keys.extend(k),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            cases.push(Case { name: format!("word {}", w), keys });
        } else {
            out!(ctx, "  (word {} not typeable on this layout, skipped)", w);
        }
    }
    cases
}

const MODE_NAMES: [&str; 3] = ["hook off", "hook on, ToUnicodeEx 0x4", "hook on, ToUnicodeEx 0"];

pub fn matrix(ctx: &mut Ctx, label: &str, hkl: isize) -> Result<(), Stop> {
    out!(ctx, "\n## Dead-key matrix: {} (HKL {:#x})\n", label, hkl as u64 & 0xFFFF_FFFF);
    let active = ctx.win.activate_layout(hkl);
    if active != hkl {
        out!(ctx, "could not activate layout on the test window thread (active {:#x})", active as u64 & 0xFFFF_FFFF);
        return Err(Stop("layout".into()));
    }
    hook::DECODE_HKL.store(hkl, Ordering::Release);
    let t = Instant::now();
    let lay = Arc::new(Layout::learn(hkl));
    out!(ctx, "Layout learned in {:.1} ms: {} dead keys, {} compositions, {} typeable chars", t.elapsed().as_secs_f64() * 1e3, lay.dead.len(), lay.compose.len(), lay.chars.len());
    ctx.sh.lock().unwrap().layout = lay.clone();
    let mut dk = String::new();
    for d in &lay.dead {
        dk.push_str(&format!(" `{}`={}", d.ch, key_name(d.key, &lay)));
    }
    out!(ctx, "Dead keys:{}", dk);
    let mut dd: Vec<String> = lay.dead_dead.iter().map(|(a, b, r, s)| format!("`{}`+`{}`→ret {} \"{}\"", a, b, r, show(s))).collect();
    dd.sort();
    dd.dedup();
    out!(ctx, "Dead key followed by dead key (flag 0, kernel): {}", dd.join(", "));
    // the research note's NFC rule vs the layout's own table
    let mut diffs = vec![];
    for ((d, b), x) in &lay.compose {
        if let Some(n) = Layout::nfc_rule(*d, *b) {
            if n != *x {
                diffs.push(format!("`{}`+{}: layout {} vs NFC {}", d, b, x, n));
            }
        }
    }
    for d in &lay.dead {
        for b in "aeiouycnAEIOUYCN".chars() {
            if !lay.compose.contains_key(&(d.ch, b)) {
                if let Some(n) = Layout::nfc_rule(d.ch, b) {
                    diffs.push(format!("`{}`+{}: layout emits both chars, NFC would give {}", d.ch, b, n));
                }
            }
        }
    }
    diffs.sort();
    diffs.dedup();
    out!(ctx, "Layout table vs the note's NFC rule: {} differences{}{}", diffs.len(), if diffs.is_empty() { "" } else { ": " }, diffs.join("; "));

    let cases = build_cases(&lay, ctx);
    out!(ctx, "{} cases × 3 hook modes\n", cases.len());

    // mode 0: hook off; 1: 0x4; 2: flag 0
    let mut res: Vec<[(String, String); 3]> = (0..cases.len()).map(|_| [(String::new(), String::new()), (String::new(), String::new()), (String::new(), String::new())]).collect();
    let mut stopped: Option<Stop> = None;
    let mut done = [0usize; 3];
    'modes: for mode in 0..3 {
        match mode {
            0 => {
                if !ctx.hook.uninstall() {
                    return Err(Stop("uninstall failed".into()));
                }
            }
            1 => {
                if !ctx.hook.install(hook::MODE_DECODE4) {
                    return Err(Stop("install failed".into()));
                }
            }
            _ => ctx.hook.set_mode(hook::MODE_DECODE0),
        }
        if let Some(saved) = load_mode(label, mode, cases.len()) {
            for (i, r) in saved.into_iter().enumerate() {
                res[i][mode] = r;
            }
            done[mode] = cases.len();
            out!(ctx, "mode {} ({}): {} cases loaded from an earlier run", mode, MODE_NAMES[mode], cases.len());
            continue;
        }
        let t = Instant::now();
        for (i, c) in cases.iter().enumerate() {
            ctx.begin_case();
            if let Err(e) = ctx.type_keys(&c.keys, hkl, 12) {
                stopped = Some(e);
                break 'modes;
            }
            ctx.settle(45);
            res[i][mode] = (ctx.win.text(), ctx.decoded());
            done[mode] = i + 1;
        }
        let v: Vec<(String, String)> = res.iter().map(|r| r[mode].clone()).collect();
        save_mode(label, mode, &v);
        out!(ctx, "mode {} ({}): {} cases in {:.1} s", mode, MODE_NAMES[mode], cases.len(), t.elapsed().as_secs_f64());
        // leave no dead key pending in the window thread
        ctx.begin_case();
        let _ = ctx.type_keys(&[KeyPress { vk: VK_SPACE.0, shift: false, altgr: false }], hkl, 10);
        ctx.settle(30);
    }
    ctx.hook.set_mode(hook::MODE_DECODE4);
    if let Some(Stop(s)) = &stopped {
        out!(ctx, "\n**Stopped during the matrix: {}** (cases done per mode: off {}, 0x4 {}, flag 0 {}). Finished modes are saved; rerun to continue.\n", s, done[0], done[1], done[2]);
        return Err(stopped.unwrap());
    }

    let (mut p4, mut p0, mut edit4ok, mut edit0ok) = (0, 0, 0, 0);
    out!(ctx, "| case | keys | Windows (hook off) | 0x4: app text | 0x4: decoded | flag 0: app text | flag 0: decoded | 0x4 | flag 0 |");
    out!(ctx, "|---|---|---|---|---|---|---|---|---|");
    for (i, c) in cases.iter().enumerate() {
        let truth = &res[i][0].0;
        let (e4, d4) = &res[i][1];
        let (e0, d0) = &res[i][2];
        let ok4 = e4 == truth && d4 == truth;
        let ok0 = e0 == truth && d0 == truth;
        p4 += ok4 as usize;
        p0 += ok0 as usize;
        edit4ok += (e4 == truth) as usize;
        edit0ok += (e0 == truth) as usize;
        let keys: Vec<String> = c.keys.iter().map(|k| key_name(*k, &lay)).collect();
        out!(ctx, "| {} | {} | {} | {} | {} | {} | {} | {} | {} |", c.name, keys.join(" "), show(truth), show(e4), show(d4), show(e0), show(d0), if ok4 { "pass" } else { "FAIL" }, if ok0 { "pass" } else { "FAIL" });
    }
    out!(ctx, "\n**{}**: flag 0x4: {}/{} pass (app text intact in {}, decoded matches in {}); flag 0: {}/{} pass (app text intact in {}).", label, p4, cases.len(), edit4ok, p4, p0, cases.len(), edit0ok);
    Ok(())
}

// ---- 2. correction with hold-and-replay, 3. undo -----------------------------------------------

fn dump_timeline(ctx: &mut Ctx, also_to: Option<&str>) {
    let sh = ctx.sh.lock().unwrap();
    let mut lines = vec![];
    for e in &sh.timeline {
        lines.push(format!("    {:9.1} µs  {:<9} vk {:02X} {} {}{}", e.t_us, format!("{:?}", e.kind), e.vk, if e.up { "up  " } else { "down" }, show(&e.text), if e.holding { "  [holding]" } else { "" }));
    }
    drop(sh);
    for l in lines {
        out!(ctx, "{}", l);
        if let Some(f) = also_to {
            append_line(f, &l);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct TrialRec {
    burst: bool,
    pass: bool,
    hold_us: f64,
    wake_us: f64,
    send_us: f64,
    held: usize,
    corrections: usize,
}

fn parse_trials(name: &str) -> Vec<TrialRec> {
    read_lines(name)
        .iter()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 7 {
                return None;
            }
            Some(TrialRec { burst: f[0] == "1", pass: f[1] == "1", hold_us: f[2].parse().ok()?, wake_us: f[3].parse().ok()?, send_us: f[4].parse().ok()?, held: f[5].parse().ok()?, corrections: f[6].parse().ok()? })
        })
        .collect()
}

fn save_trial(name: &str, r: &TrialRec) {
    append_line(name, &format!("{}\t{}\t{:.1}\t{:.1}\t{:.1}\t{}\t{}", r.burst as u8, r.pass as u8, r.hold_us, r.wake_us, r.send_us, r.held, r.corrections));
}

pub fn correction_trials(ctx: &mut Ctx, hkl: isize, n: usize) -> Result<(), Stop> {
    out!(ctx, "\n## Correction with hold-and-replay: {} trials of \"teh cat \"\n", n);
    if !ctx.hook.install(hook::MODE_DECODE4) {
        return Err(Stop("install".into()));
    }
    hook::DECODE_HKL.store(hkl, Ordering::Release);
    let lay = ctx.sh.lock().unwrap().layout.clone();
    let mut keys = vec![];
    for c in "teh cat ".chars() {
        keys.extend(lay.keys_for(c).ok_or_else(|| Stop(format!("cannot type {}", c)))?);
    }
    let early = hook::EARLY.load(Ordering::Relaxed);
    let (tsv, failf) = if early { ("correct-early.tsv", "correct-early-failures.md") } else { ("correct.tsv", "correct-failures.md") };
    if early {
        out!(ctx, "Early hold release ON: the hook clears HOLDING when it sees the first event of our own SendInput, if no real key was held until then.");
    }
    let mut recs = parse_trials(tsv);
    if !recs.is_empty() {
        out!(ctx, "{} trials loaded from earlier runs.", recs.len());
    }
    let failures_before = read_lines(failf);
    let mut stopped = None;
    let start = recs.len();
    for i in start..n {
        let burst = i % 5 == 4;
        let (lo, hi) = if burst { (5, 5) } else { (8, 20) };
        ctx.begin_case();
        if let Err(e) = ctx.type_keys_rand(&keys, hkl, lo, hi) {
            stopped = Some(e);
            break;
        }
        ctx.settle(120);
        let text = ctx.win.text();
        let decoded = ctx.decoded();
        let (holds, aborts) = {
            let sh = ctx.sh.lock().unwrap();
            (sh.holds.clone(), sh.aborts)
        };
        let ok = text == "the cat " && decoded == "the cat " && holds.len() == 1 && !holds[0].aborted;
        let h = holds.first().cloned().unwrap_or_default();
        let r = TrialRec { burst, pass: ok, hold_us: h.hold_us, wake_us: h.wake_us, send_us: h.send_us, held: h.held_keys, corrections: holds.len() };
        if !ok {
            let head = format!("FAIL trial {} (gaps {}–{} ms): app text \"{}\", decoded \"{}\", corrections {}, aborts {}", i, lo, hi, show(&text), show(&decoded), holds.len(), aborts);
            out!(ctx, "{}", head);
            append_line(failf, &head);
            dump_timeline(ctx, Some(failf));
        }
        save_trial(tsv, &r);
        recs.push(r);
    }
    if !failures_before.is_empty() {
        out!(ctx, "Failures recorded in earlier runs:");
        for l in failures_before {
            out!(ctx, "{}", l);
        }
    }
    let total = recs.len();
    let pass = recs.iter().filter(|r| r.pass).count();
    out!(ctx, "Pass: {}/{} ({:.1}%){}", pass, total, pass as f64 * 100.0 / total.max(1) as f64, if total < n { format!(" — {} of {} trials done so far", total, n) } else { String::new() });
    for burst in [false, true] {
        let t = recs.iter().filter(|r| r.burst == burst).count();
        let p = recs.iter().filter(|r| r.burst == burst && r.pass).count();
        out!(ctx, "  gaps {}: {}/{}", if burst { "5 ms burst" } else { "8–20 ms" }, p, t);
    }
    let with: Vec<&TrialRec> = recs.iter().filter(|r| r.corrections >= 1).collect();
    let mut holds: Vec<f64> = with.iter().map(|r| r.hold_us).collect();
    let mut wakes: Vec<f64> = with.iter().map(|r| r.wake_us).collect();
    let mut sends: Vec<f64> = with.iter().map(|r| r.send_us).collect();
    out!(ctx, "Hold duration (boundary seen by hook → hold released): p50 {:.0} µs, p90 {:.0} µs, p99 {:.0} µs, max {:.0} µs", qpc::pct(&mut holds, 0.5), qpc::pct(&mut holds, 0.9), qpc::pct(&mut holds, 0.99), qpc::pct(&mut holds, 1.0));
    out!(ctx, "Engine wake-up (hook → engine thread): p50 {:.0} µs, p99 {:.0} µs, max {:.0} µs", qpc::pct(&mut wakes, 0.5), qpc::pct(&mut wakes, 0.99), qpc::pct(&mut wakes, 1.0));
    out!(ctx, "The correction's SendInput call (14 events: 3× Backspace down/up + \"the \" as Unicode): p50 {:.0} µs, p99 {:.0} µs, max {:.0} µs", qpc::pct(&mut sends, 0.5), qpc::pct(&mut sends, 0.99), qpc::pct(&mut sends, 1.0));
    let mut hist = std::collections::BTreeMap::new();
    for r in &with {
        *hist.entry(r.held).or_insert(0) += 1;
    }
    out!(ctx, "Keys held during the correction: {}", hist.iter().map(|(k, v)| format!("{} ×{}", k, v)).collect::<Vec<_>>().join(", "));
    let late = ctx.sh.lock().unwrap().late_held;
    out!(ctx, "Late held keys this run (replayed after the hold ended): {}. Early releases by the hook this run: {}.", late, hook::EARLY_RELEASES.load(Ordering::Relaxed));
    match stopped {
        Some(s) => Err(s),
        None => Ok(()),
    }
}

pub fn undo_trials(ctx: &mut Ctx, hkl: isize, n: usize) -> Result<(), Stop> {
    out!(ctx, "\n## Backspace undo: {} trials of \"teh \" + Backspace\n", n);
    if !ctx.hook.install(hook::MODE_DECODE4) {
        return Err(Stop("install".into()));
    }
    let lay = ctx.sh.lock().unwrap().layout.clone();
    let mut keys = vec![];
    for c in "teh ".chars() {
        keys.extend(lay.keys_for(c).ok_or_else(|| Stop(format!("cannot type {}", c)))?);
    }
    let bs = KeyPress { vk: VK_BACK.0, shift: false, altgr: false };
    let utsv = if hook::EARLY.load(Ordering::Relaxed) { "undo-early.tsv" } else { "undo.tsv" };
    let mut recs = parse_trials(utsv);
    if !recs.is_empty() {
        out!(ctx, "{} trials loaded from earlier runs.", recs.len());
    }
    let mut stopped = None;
    for i in recs.len()..n {
        ctx.begin_case();
        if let Err(e) = ctx.type_keys_rand(&keys, hkl, 8, 20) {
            stopped = Some(e);
            break;
        }
        let pause = ctx.rng.range(5, 60);
        std::thread::sleep(Duration::from_millis(pause));
        if let Err(e) = ctx.press(bs, hkl, 10) {
            stopped = Some(e);
            break;
        }
        ctx.settle(120);
        let text = ctx.win.text();
        let decoded = ctx.decoded();
        let holds = ctx.sh.lock().unwrap().holds.clone();
        let ok = text == "teh " && decoded == "teh " && holds.len() == 2 && holds[1].undo;
        if !ok {
            out!(ctx, "FAIL undo trial {} (pause {} ms): app text \"{}\", decoded \"{}\", holds {}", i, pause, show(&text), show(&decoded), holds.len());
            dump_timeline(ctx, None);
        }
        let h = holds.get(1).cloned().unwrap_or_default();
        let r = TrialRec { burst: false, pass: ok, hold_us: h.hold_us, wake_us: h.wake_us, send_us: h.send_us, held: h.held_keys, corrections: holds.len() };
        save_trial(utsv, &r);
        recs.push(r);
    }
    let pass = recs.iter().filter(|r| r.pass).count();
    let mut holds: Vec<f64> = recs.iter().filter(|r| r.corrections == 2).map(|r| r.hold_us).collect();
    out!(ctx, "Pass: {}/{}{}. Undo hold: p50 {:.0} µs, p99 {:.0} µs, max {:.0} µs", pass, recs.len(), if recs.len() < n { " so far" } else { "" }, qpc::pct(&mut holds, 0.5), qpc::pct(&mut holds, 0.99), qpc::pct(&mut holds, 1.0));
    if let Some(s) = stopped {
        return Err(s);
    }
    // and: a Backspace that is NOT right after a correction stays a plain Backspace
    ctx.begin_case();
    let mut k2 = vec![];
    for c in "cat".chars() {
        k2.extend(lay.keys_for(c).unwrap());
    }
    ctx.type_keys(&k2, hkl, 12)?;
    ctx.press(bs, hkl, 10)?;
    ctx.settle(80);
    let t = ctx.win.text();
    out!(ctx, "Plain Backspace after \"cat\": app text \"{}\" ({})", show(&t), if t == "ca" { "pass" } else { "FAIL" });
    Ok(())
}

// ---- 4. timing, 5. probe ---------------------------------------------------------------------------

pub fn timing(ctx: &mut Ctx) {
    out!(ctx, "\n## Hook callback timing (QueryPerformanceCounter, this run)\n");
    out!(ctx, "- all callbacks: {}", hook::hist_all().summary());
    out!(ctx, "- callbacks that decoded (ToUnicodeEx inside): {}", hook::hist_decode().summary());
    out!(ctx, "- the ToUnicodeEx call alone, flag 0x4: {}", hook::hist_tounicode().summary());
    out!(ctx, "- the ToUnicodeEx call alone, flag 0: {}", hook::hist_tounicode0().summary());
    out!(ctx, "- counters: callbacks {}, swallowed {}, held {}, ours seen {}; foreground-settle waits before SendInput: {}", hook::CALLBACKS.load(Ordering::Relaxed), hook::SWALLOWED.load(Ordering::Relaxed), hook::HELD.load(Ordering::Relaxed), hook::OURS_SEEN.load(Ordering::Relaxed), FG_WAITS.load(Ordering::Relaxed));
}

fn probe(ctx: &Ctx, vk: u16, up: bool) -> Result<Option<f64>, Stop> {
    let n0 = hook::PROBES_SEEN.load(Ordering::Acquire);
    let t0 = qpc::now();
    ctx.send(&[inject::vk_event(vk, 0, up, MARK_PROBE)])?;
    let deadline = Instant::now() + Duration::from_millis(150);
    while Instant::now() < deadline {
        if hook::PROBES_SEEN.load(Ordering::Acquire) > n0 {
            return Ok(Some(qpc::ticks_to_us(hook::LAST_PROBE_T.load(Ordering::Relaxed) - t0)));
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    Ok(None)
}

fn hooks_timeout_registry() -> String {
    use windows::Win32::System::Registry::*;
    use windows::core::w;
    let mut val = 0u32;
    let mut size = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Control Panel\\Desktop"), w!("LowLevelHooksTimeout"), RRF_RT_REG_DWORD, None, Some(&mut val as *mut u32 as *mut _), Some(&mut size)) };
    if r.is_ok() { format!("{} ms", val) } else { "not set (OS default)".into() }
}

/// How long one SendInput call takes, by event count, with and without our own LL hook.
/// Events are key-ups of the unassigned probe VK (they type nothing).
pub fn sendinput_cost(ctx: &mut Ctx) -> Result<(), Stop> {
    out!(ctx, "\n## SendInput call duration (marked key-ups of an unassigned VK; nothing typed)\n");
    out!(ctx, "| events per call | our hook off: p50 / max | our hook on (decode 0x4): p50 / max | per event (hook on) |");
    out!(ctx, "|---|---|---|---|");
    for &n in &[1usize, 2, 4, 8, 16, 32] {
        let mut cols = vec![];
        for on in [false, true] {
            if on {
                if !ctx.hook.install(hook::MODE_DECODE4) {
                    return Err(Stop("install".into()));
                }
            } else if !ctx.hook.uninstall() {
                return Err(Stop("uninstall".into()));
            }
            std::thread::sleep(Duration::from_millis(30));
            let inputs: Vec<INPUT> = (0..n).map(|_| inject::vk_event(hook::VK_PROBE, 0, true, MARK_PROBE)).collect();
            let mut v = vec![];
            for _ in 0..12 {
                if !ctx.win.is_foreground() {
                    return Err(Stop(format!("foreground window is not ours ({}): run stopped", window_desc())));
                }
                let t0 = qpc::now();
                inject::send(&inputs);
                v.push(qpc::ticks_to_us(qpc::now() - t0));
                std::thread::sleep(Duration::from_millis(15));
            }
            cols.push((qpc::pct(&mut v.clone(), 0.5), qpc::pct(&mut v.clone(), 1.0)));
        }
        out!(ctx, "| {} | {:.0} µs / {:.0} µs | {:.0} µs / {:.0} µs | {:.0} µs |", n, cols[0].0, cols[0].1, cols[1].0, cols[1].1, cols[1].0 / n as f64);
    }
    // the real correction payload: 6 vk events (3× Backspace down/up) + 8 Unicode events ("the ")
    let mut v_corr = vec![];
    let mut v_uni = vec![];
    for _ in 0..12 {
        ctx.begin_case();
        let mut inputs = vec![];
        for _ in 0..3 {
            inputs.push(inject::vk_event(VK_BACK.0, 0, false, hook::MARK_OURS));
            inputs.push(inject::vk_event(VK_BACK.0, 0, true, hook::MARK_OURS));
        }
        inputs.extend(inject::unicode_text("the ", hook::MARK_OURS));
        if !ctx.win.is_foreground() {
            return Err(Stop(format!("foreground window is not ours ({}): run stopped", window_desc())));
        }
        let t0 = qpc::now();
        inject::send(&inputs);
        v_corr.push(qpc::ticks_to_us(qpc::now() - t0));
        std::thread::sleep(Duration::from_millis(40));
        let inputs = inject::unicode_text("the ", hook::MARK_OURS);
        let t0 = qpc::now();
        inject::send(&inputs);
        v_uni.push(qpc::ticks_to_us(qpc::now() - t0));
        std::thread::sleep(Duration::from_millis(40));
    }
    out!(ctx, "\nThe correction payload itself (3× Backspace down/up + \"the \" as 8 Unicode events = 14 events, hook on): p50 {:.0} µs, max {:.0} µs. \"the \" alone (8 Unicode events): p50 {:.0} µs, max {:.0} µs.", qpc::pct(&mut v_corr.clone(), 0.5), qpc::pct(&mut v_corr.clone(), 1.0), qpc::pct(&mut v_uni.clone(), 0.5), qpc::pct(&mut v_uni.clone(), 1.0));
    Ok(())
}

pub fn probe_test(ctx: &mut Ctx, strikes: u32, slow_ms: u32) -> Result<(), Stop> {
    sendinput_cost(ctx)?;
    out!(ctx, "\n## Hook-loss detection\n");
    if !ctx.hook.install(hook::MODE_DECODE4) {
        return Err(Stop("install".into()));
    }
    ctx.begin_case();
    let mut lat = vec![];
    let mut seen = 0;
    for _ in 0..20 {
        if let Some(us) = probe(ctx, hook::VK_PROBE, true)? {
            seen += 1;
            lat.push(us);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    ctx.settle(50);
    let t = ctx.win.text();
    out!(ctx, "Probe (key-up of unassigned VK 0xE8, dwExtraInfo marker) with the hook installed: seen {}/20; SendInput → hook callback latency p50 {:.0} µs, max {:.0} µs; EDIT text after 20 probes: \"{}\" ({})", seen, qpc::pct(&mut lat.clone(), 0.5), qpc::pct(&mut lat.clone(), 1.0), show(&t), if t.is_empty() { "types nothing, good" } else { "TYPED SOMETHING" });
    ctx.begin_case();
    let seen_dn = probe(ctx, hook::VK_PROBE, false)?.is_some();
    let _ = probe(ctx, hook::VK_PROBE, true)?;
    ctx.settle(50);
    let t = ctx.win.text();
    out!(ctx, "Probe as key-down + key-up: seen {}, EDIT text \"{}\"", seen_dn, show(&t));

    let t0 = Instant::now();
    let ok = ctx.hook.uninstall();
    out!(ctx, "UnhookWindowsHookEx: {} in {:.1} ms", if ok { "ok" } else { "FAILED" }, t0.elapsed().as_secs_f64() * 1e3);
    let r = probe(ctx, hook::VK_PROBE, true)?;
    out!(ctx, "Probe with the hook removed: {} → a missing probe {} a lost hook", if r.is_some() { "SEEN (unexpected)" } else { "not seen within 150 ms" }, if r.is_none() { "detects" } else { "does not detect" });
    let t0 = Instant::now();
    let ok = ctx.hook.install(hook::MODE_DECODE4);
    let r = probe(ctx, hook::VK_PROBE, true)?;
    out!(ctx, "Re-install: {} in {:.1} ms; probe after re-install: {}", if ok { "ok" } else { "FAILED" }, t0.elapsed().as_secs_f64() * 1e3, if r.is_some() { "seen" } else { "NOT SEEN" });

    out!(ctx, "\nSlow-callback strikes: HKCU\\Control Panel\\Desktop\\LowLevelHooksTimeout = {}. Each strike: the callback sleeps {} ms on a marked probe key (only that key is delayed; nobody is typing).", hooks_timeout_registry(), slow_ms);
    hook::SLOW_PROBE_MS.store(slow_ms, Ordering::Release);
    let mut removed_at = None;
    for s in 1..=strikes {
        let n0 = hook::SLOW_STRIKES.load(Ordering::Relaxed);
        if let Err(e) = ctx.send(&[inject::vk_event(hook::VK_SLOW_PROBE, 0, false, MARK_PROBE), inject::vk_event(hook::VK_SLOW_PROBE, 0, true, MARK_PROBE)]) {
            hook::SLOW_PROBE_MS.store(0, Ordering::Release);
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(slow_ms as u64 + 250));
        let struck = hook::SLOW_STRIKES.load(Ordering::Relaxed) > n0;
        let alive = match probe(ctx, hook::VK_PROBE, true) {
            Ok(a) => a.is_some(),
            Err(e) => {
                hook::SLOW_PROBE_MS.store(0, Ordering::Release);
                return Err(e);
            }
        };
        out!(ctx, "  strike {}: callback {}; hook {}", s, if struck { "ran (slept)" } else { "NOT called" }, if alive { "alive" } else { "GONE" });
        if !alive {
            removed_at = Some(s);
            break;
        }
    }
    hook::SLOW_PROBE_MS.store(0, Ordering::Release);
    match removed_at {
        Some(s) => out!(ctx, "Windows removed the hook after {} slow callback(s) of {} ms.", s, slow_ms),
        None => out!(ctx, "Hook still installed after {} slow callbacks of {} ms (not removed).", strikes, slow_ms),
    }
    let ok_un = ctx.hook.uninstall();
    let ok_in = ctx.hook.install(hook::MODE_DECODE4);
    let r = probe(ctx, hook::VK_PROBE, true)?;
    out!(ctx, "After the strikes: UnhookWindowsHookEx {}, SetWindowsHookEx {}, probe {}", if ok_un { "ok" } else { "FAILED (stale handle)" }, if ok_in { "ok" } else { "FAILED" }, if r.is_some() { "seen" } else { "NOT SEEN" });
    Ok(())
}

// ---- layouts -------------------------------------------------------------------------------------

pub fn layout_list() -> Vec<isize> {
    unsafe {
        let n = GetKeyboardLayoutList(None);
        let mut v = vec![HKL(std::ptr::null_mut()); n.max(0) as usize];
        let n = GetKeyboardLayoutList(Some(&mut v));
        v.truncate(n.max(0) as usize);
        v.iter().map(|h| h.0 as isize).collect()
    }
}

pub fn fg_layout() -> isize {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(fg, None);
        GetKeyboardLayout(tid).0 as isize
    }
}

pub fn fmt_hkls(v: &[isize]) -> String {
    v.iter().map(|h| format!("{:#010x}", *h as u64 & 0xFFFF_FFFF)).collect::<Vec<_>>().join(", ")
}

/// Everything, in order. `extra_layouts`: KLIDs to load temporarily for the matrix.
/// `separate`: host the target window in a second `keys.exe target` process.
pub fn run(what: &str, extra_layouts: &[&str], separate: bool, early: bool) {
    hook::EARLY.store(early, Ordering::Release);
    let list0 = layout_list();
    let fg0 = fg_layout();
    let fg0_desc = window_desc();
    let (hookt, rx) = hook::start();
    let mut child: Option<std::process::Child> = None;
    let win = if separate {
        use std::io::BufRead;
        let exe = std::env::current_exe().expect("exe path");
        let mut c = std::process::Command::new(exe).arg("target").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().expect("spawn target");
        let mut line = String::new();
        std::io::BufReader::new(c.stdout.take().unwrap()).read_line(&mut line).expect("target handshake");
        let nums: Vec<i64> = line.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if nums.len() != 3 {
            eprintln!("target process said: {}", line.trim());
            return;
        }
        let w = TestWin::attach(nums[0] as isize, nums[1] as isize, nums[2] as u32);
        child = Some(c);
        w
    } else {
        TestWin::create("WinAutocorrect keys spike: test target (do not type here)")
    };
    std::thread::sleep(Duration::from_millis(200));
    let home_hkl = win.layout();
    let lay = Arc::new(Layout::learn(home_hkl));
    let sh = engine::start(rx, lay, false);
    engine::REQUIRED_FG.store(win.hwnd.0 as isize, Ordering::Release);
    let mut ctx = Ctx { win, hook: hookt, sh, rng: Rng::new(0x9E37_79B9_7F4A_7C15 ^ qpc::now() as u64), out: String::new() };
    out!(ctx, "# keys spike run `{}`{}{}, {}\n", what, if separate { " (target window in a separate process)" } else { " (target window in this process)" }, if early { ", early hold release" } else { "" }, chrono_now());
    out!(ctx, "Installed layouts: {}. Foreground before: {} with layout {:#010x}. Test window thread layout: {:#010x}.", fmt_hkls(&list0), fg0_desc, fg0 as u64 & 0xFFFF_FFFF, home_hkl as u64 & 0xFFFF_FFFF);
    if !ctx.win.bring_to_front() {
        out!(ctx, "Could not bring the test window to the foreground ({} is in front); nothing injected.", window_desc());
        ctx.win.close();
        return;
    }
    hook::hist_all().reset();
    hook::hist_decode().reset();
    hook::hist_tounicode().reset();
    hook::hist_tounicode0().reset();

    let r = (|| -> Result<(), Stop> {
        // US-International = the layout substituted for 00000409 in this user's Preload list
        let intl = list0.iter().copied().find(|h| (*h as u64 & 0xFFFF_FFFF) == 0xF0010409).unwrap_or(home_hkl);
        if what == "all" || what == "matrix" {
            matrix(&mut ctx, if separate { "US-International (separate process)" } else { "US-International" }, intl)?;
            if what == "matrix" {
                if let Some(us) = list0.iter().copied().find(|h| (*h as u64 & 0xFFFF_FFFF) == 0x04091009) {
                    matrix(&mut ctx, "US (1009:00000409)", us)?;
                }
            }
            for klid in extra_layouts {
                let h = ctx.win.load_layout(klid);
                if h == 0 {
                    out!(ctx, "\nLoadKeyboardLayout({}) failed; skipped.", klid);
                    continue;
                }
                let added = !list0.contains(&h);
                out!(ctx, "\nLoaded layout {} → HKL {:#010x} ({})", klid, h as u64 & 0xFFFF_FFFF, if added { "temporarily added to the user's list" } else { "already installed" });
                let r = matrix(&mut ctx, &format!("KLID {}", klid), h);
                ctx.win.activate_layout(home_hkl);
                if added {
                    let ok = ctx.win.unload_layout(h);
                    out!(ctx, "UnloadKeyboardLayout: {}. Layout list now: {}", if ok { "ok" } else { "FAILED" }, fmt_hkls(&layout_list()));
                }
                r?;
            }
            ctx.win.activate_layout(home_hkl);
            hook::DECODE_HKL.store(home_hkl, Ordering::Release);
            ctx.sh.lock().unwrap().layout = Arc::new(Layout::learn(home_hkl));
        }
        if what == "all" || what == "correct" {
            correction_trials(&mut ctx, home_hkl, 200)?;
        }
        if what == "all" || what == "undo" {
            undo_trials(&mut ctx, home_hkl, 50)?;
        }
        if what == "all" || what == "probe" {
            probe_test(&mut ctx, 12, 1100)?;
        }
        Ok(())
    })();
    let stopped = r.is_err();
    if let Err(Stop(s)) = r {
        out!(ctx, "\n**RUN STOPPED: {}** — rerun the same command to continue; finished parts are kept.", s);
    }
    timing(&mut ctx);
    engine::REQUIRED_FG.store(0, Ordering::Release);
    ctx.hook.uninstall();
    ctx.win.activate_layout(home_hkl);
    let list1 = layout_list();
    ctx.win.close();
    if let Some(mut c) = child {
        use std::io::Write;
        if let Some(mut si) = c.stdin.take() {
            let _ = si.write_all(b"quit\n");
        }
        std::thread::sleep(Duration::from_millis(300));
        let _ = c.kill();
    }
    std::thread::sleep(Duration::from_millis(300));
    let fg1 = fg_layout();
    out!(ctx, "\n## Layout check\n\nInstalled layouts after: {} ({}). Foreground layout after: {:#010x} ({}).", fmt_hkls(&list1), if list1 == list0 { "unchanged" } else { "CHANGED" }, fg1 as u64 & 0xFFFF_FFFF, if fg1 == fg0 { "unchanged" } else { "different window in front now" });
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("results");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("run-{}{}{}{}.md", what, if separate { "-separate" } else { "" }, if early { "-early" } else { "" }, if stopped { "-partial" } else { "" }));
    if std::fs::write(&path, &ctx.out).is_ok() {
        println!("\n(saved to {})", path.display());
    }
}

fn chrono_now() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}
