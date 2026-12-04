//! WinAutocorrect M0 spike: the keystroke path, measured.
//!
//!   keys.exe            = keys.exe auto      everything against our own EDIT window
//!   keys.exe matrix     dead-key matrix only (US-International + US)
//!   keys.exe matrix --layouts 0000040C,00011009   also load these KLIDs temporarily
//!   keys.exe correct    200 hold-and-replay trials
//!   keys.exe undo       Backspace undo trials
//!   keys.exe probe      hook-loss detection (includes ~15 s of deliberate slow callbacks)
//!   keys.exe manual     hotkey Ctrl+Shift+Alt+K types test lines into the focused app

mod auto;
mod clip;
mod decode;
mod engine;
mod hook;
mod inject;
mod manual;
mod qpc;
mod testwin;

fn main() {
    unsafe {
        let _ = windows::Win32::System::Console::SetConsoleOutputCP(65001);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.first().map(|s| s.as_str()).unwrap_or("auto");
    let mut extra: Vec<&str> = vec![];
    if let Some(i) = args.iter().position(|a| a == "--layouts") {
        if let Some(l) = args.get(i + 1) {
            extra = l.split(',').filter(|s| !s.is_empty()).collect();
        }
    }
    let separate = args.iter().any(|a| a == "--separate");
    let early = args.iter().any(|a| a == "--early");
    let selftest = args.iter().any(|a| a == "--selftest");
    if args.iter().any(|a| a == "--fresh") {
        auto::clear_state();
    }
    match what {
        "manual" => manual::run(selftest),
        "target" => testwin::TestWin::serve(),
        "auto" => auto::run("all", &extra, separate, early),
        "matrix" | "correct" | "undo" | "probe" => auto::run(what, &extra, separate, early),
        _ => {
            eprintln!("usage: keys.exe [auto|matrix|correct|undo|probe|manual] [--layouts KLID,KLID]");
            std::process::exit(2);
        }
    }
}
