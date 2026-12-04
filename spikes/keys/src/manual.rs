//! `keys.exe manual`: global hotkey Ctrl+Shift+Alt+K types a labelled test line into whatever has
//! focus, one injection method per press, in rotation: U (Unicode) → S (scan codes) → P (paste)
//! → live correction. Prints the foreground process and what was sent. Never logs what the user types.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PWSTR;

use crate::clip;
use crate::decode::{KeyPress, Layout};
use crate::hook::{self, MARK_OURS, MARK_TEST};
use crate::inject;

const TEXT: &str = "éàçœ«€ ok";
const HOTKEY_ID: i32 = 1;

fn fg_process() -> (String, isize, u32) {
    unsafe {
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
        let hkl = GetKeyboardLayout(tid).0 as isize;
        let mut name = String::from("?");
        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 1024];
            let mut n = buf.len() as u32;
            if QueryFullProcessImageNameW(h, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                let full = String::from_utf16_lossy(&buf[..n as usize]);
                name = full.rsplit('\\').next().unwrap_or(&full).to_string();
            }
            let _ = CloseHandle(h);
        }
        (name, hkl, pid)
    }
}

fn mods_down() -> bool {
    unsafe {
        [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| GetAsyncKeyState(k.0 as i32) as u16 & 0x8000 != 0)
    }
}

fn wait_mods_up() -> bool {
    let t0 = Instant::now();
    while mods_down() {
        if t0.elapsed() > Duration::from_secs(3) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(30));
    true
}

fn press_scan(kp: KeyPress, hkl: isize, mark: usize, gap_ms: u64) {
    let ev = inject::press_events(kp, hkl, mark);
    let n = ev.len();
    if n == 2 {
        inject::send(&ev);
    } else {
        let (md, rest) = ev.split_at((n - 2) / 2);
        let (key, mu) = rest.split_at(2);
        inject::send(md);
        std::thread::sleep(Duration::from_millis(3));
        inject::send(key);
        std::thread::sleep(Duration::from_millis(3));
        inject::send(mu);
    }
    std::thread::sleep(Duration::from_millis(gap_ms));
}

fn method_unicode(label: &str) -> String {
    let s = format!("{}{}", label, TEXT);
    let n = inject::send(&inject::unicode_text(&s, MARK_OURS));
    format!("KEYEVENTF_UNICODE, one SendInput of {} events ({} accepted): \"{}\"", s.encode_utf16().count() * 2, n, s)
}

fn method_scan(label: &str, hkl: isize, layouts: &mut HashMap<isize, Arc<Layout>>) -> String {
    let lay = layouts.entry(hkl).or_insert_with(|| Arc::new(Layout::learn(hkl))).clone();
    let s = format!("{}{}", label, TEXT);
    let mut skipped = vec![];
    let mut how = vec![];
    for c in s.chars() {
        match lay.keys_for(c) {
            Some(keys) => {
                how.push(format!("{}={}", c, keys.len()));
                for k in keys {
                    press_scan(k, hkl, MARK_OURS, 8);
                }
            }
            None => skipped.push(c),
        }
    }
    format!(
        "scan codes via VkKeyScanEx + the layout's dead keys (layout {:#010x}): \"{}\"; keys per char: {}{}",
        hkl as u64 & 0xFFFF_FFFF,
        s,
        how.join(" "),
        if skipped.is_empty() { String::new() } else { format!("; NOT typeable on this layout, skipped: {:?}", skipped) }
    )
}

fn method_paste(label: &str, hkl: isize) -> String {
    let s = format!("{}{}", label, TEXT);
    let saved = clip::text();
    if let Err(e) = clip::set(&s) {
        return format!("clipboard set failed: {}", e);
    }
    std::thread::sleep(Duration::from_millis(30));
    inject::send(&[inject::vk_event(VK_LCONTROL.0, hkl, false, MARK_OURS), inject::vk_event(0x56, hkl, false, MARK_OURS)]);
    std::thread::sleep(Duration::from_millis(30));
    inject::send(&[inject::vk_event(0x56, hkl, true, MARK_OURS), inject::vk_event(VK_LCONTROL.0, hkl, true, MARK_OURS)]);
    std::thread::sleep(Duration::from_millis(250));
    let restored = match &saved {
        Some(t) => clip::set(t).is_ok(),
        None => clip::set("").is_ok(),
    };
    format!("clipboard + Ctrl+V: \"{}\"; clipboard {} ({})", s, if restored { "restored" } else { "NOT restored" }, if saved.is_some() { "had text" } else { "had no text; now empty" })
}

fn method_correction(hkl: isize, layouts: &mut HashMap<isize, Arc<Layout>>) -> String {
    let lay = layouts.entry(hkl).or_insert_with(|| Arc::new(Layout::learn(hkl))).clone();
    let before = hook::SWALLOWED.load(Ordering::Relaxed);
    for c in "teh ".chars() {
        match lay.keys_for(c) {
            Some(keys) => {
                for k in keys {
                    press_scan(k, hkl, MARK_TEST, 15);
                }
            }
            None => return format!("cannot type '{}' on layout {:#x}", c, hkl),
        }
    }
    std::thread::sleep(Duration::from_millis(100));
    let swallowed = hook::SWALLOWED.load(Ordering::Relaxed) - before;
    format!(
        "typed \"teh \" as scan codes (real typing to the hook); the engine should have swallowed the Space and sent [Backspace×3, \"the\", \" \"] in one SendInput → expect \"the \". Hook swallowed {} event(s){}. Press Backspace now to test the undo (expect \"teh \" back).",
        swallowed,
        if swallowed >= 2 { ", correction fired" } else { ": correction did NOT fire" }
    )
}

/// `--selftest`: our own EDIT window in front, the real hotkey injected 4 times, the EDIT read back.
fn selftest_thread(main_tid: u32, win: Arc<crate::testwin::TestWin>) {
    std::thread::spawn(move || unsafe {
        std::thread::sleep(Duration::from_millis(800));
        let hkl = GetKeyboardLayout(0).0 as isize;
        for i in 0..4 {
            if !win.is_foreground() {
                println!("selftest: our window is not in front ({}), stopping", crate::auto::window_desc());
                break;
            }
            win.clear();
            // the chord as a user would press it: modifiers down, K, all up
            let down = [VK_LCONTROL.0, VK_LSHIFT.0, VK_LMENU.0, 0x4B];
            for vk in down {
                inject::send(&[inject::vk_event(vk, hkl, false, MARK_TEST)]);
                std::thread::sleep(Duration::from_millis(15));
            }
            for vk in down.iter().rev() {
                inject::send(&[inject::vk_event(*vk, hkl, true, MARK_TEST)]);
                std::thread::sleep(Duration::from_millis(15));
            }
            std::thread::sleep(Duration::from_millis(1500));
            println!("selftest {}: EDIT text = \"{}\"", i + 1, win.text());
        }
        let _ = PostThreadMessageW(main_tid, WM_QUIT, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
    });
}

pub fn run(selftest: bool) {
    println!("WinAutocorrect keys spike: manual mode");
    println!("  Hotkey: Ctrl+Shift+Alt+K (RegisterHotKey, MOD_NOREPEAT). Each press types one labelled line into the");
    println!("  focused field, in rotation: U (KEYEVENTF_UNICODE) → S (scan codes) → P (clipboard paste) → live correction.");
    println!("  Text: \"{}\". No Enter is ever sent. Nothing you type is logged. Ctrl+C here quits.", TEXT);
    println!("  Steps per app: click into the text field, press the hotkey 4 times (release the keys after each press),");
    println!("  read the 4 results, then come back here and read what was sent.\n");

    let (hookt, rx) = hook::start();
    let (_, hkl0, _) = fg_process();
    let mut layouts: HashMap<isize, Arc<Layout>> = HashMap::new();
    let lay0 = Arc::new(Layout::learn(hkl0));
    layouts.insert(hkl0, lay0.clone());
    let sh = crate::engine::start(rx, lay0, true);
    hook::DECODE_HKL.store(hkl0, Ordering::Release);
    if !hookt.install(hook::MODE_DECODE4) {
        println!("could not install the keyboard hook; the correction method will not work");
    } else {
        println!("hook installed (ToUnicodeEx flag 0x4, quiet engine: lexicon = {{teh → the}}; typing \"teh \" anywhere corrects it, Backspace undoes)");
    }
    unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        if let Err(e) = RegisterHotKey(None, HOTKEY_ID, MOD_CONTROL | MOD_SHIFT | MOD_ALT | MOD_NOREPEAT, 0x4B) {
            println!("RegisterHotKey(Ctrl+Shift+Alt+K) failed: {} (already used by another app?)", e);
            return;
        }
        println!("Ctrl+Shift+Alt+K registered. Waiting…\n");
        if selftest {
            let win = Arc::new(crate::testwin::TestWin::create("WinAutocorrect keys spike: manual self-test target"));
            if !win.bring_to_front() {
                println!("selftest: could not bring our window to the front; nothing injected");
                return;
            }
            selftest_thread(GetCurrentThreadId(), win);
        }
        let mut rot = 0usize;
        let mut n = 0usize;
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message != WM_HOTKEY {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                continue;
            }
            n += 1;
            let method = ["U", "S", "P", "correction"][rot % 4];
            let (name, hkl, pid) = fg_process();
            hook::DECODE_HKL.store(hkl, Ordering::Release);
            if let Some(l) = layouts.get(&hkl) {
                sh.lock().unwrap().layout = l.clone();
            }
            print!("[{}] {} → {} (pid {}, layout {:#010x}): waiting for modifiers to lift… ", n, method, name, pid, hkl as u64 & 0xFFFF_FFFF);
            if !wait_mods_up() {
                println!("modifiers still down after 3 s, skipped");
                continue;
            }
            let (name2, _, _) = fg_process();
            if name2 != name {
                println!("foreground changed to {} while waiting, skipped", name2);
                continue;
            }
            let what = match rot % 4 {
                0 => method_unicode("U:"),
                1 => method_scan("S:", hkl, &mut layouts),
                2 => method_paste("P:", hkl),
                _ => method_correction(hkl, &mut layouts),
            };
            println!("sent {}", what);
            let (aborts, late) = {
                let s = sh.lock().unwrap();
                (s.aborts, s.late_held)
            };
            if aborts > 0 || late > 0 {
                println!("  (engine: hold aborts {}, late held keys {})", aborts, late);
            }
            println!("  hook timing so far: {}", hook::hist_all().summary());
            rot += 1;
        }
        let _ = UnregisterHotKey(None, HOTKEY_ID);
    }
    hookt.uninstall();
}
