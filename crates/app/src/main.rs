//! WinAutocorrect.exe: the tray app. Flags:
//!
//!   WinAutocorrect.exe                 start (a second start wakes the running one: its settings open)
//!   WinAutocorrect.exe --tray          start hidden (what the Run key uses)
//!   WinAutocorrect.exe --quit          quit the running one
//!   WinAutocorrect.exe --toggle        turn the running one on or off
//!   WinAutocorrect.exe --settings      open the running one's settings window
//!   WinAutocorrect.exe --settings-only [PAGE]  the settings window alone: no hook, tray or hotkey
//!   WinAutocorrect.exe --download-data download the dictionaries (and the sentence model) and exit
//!   WinAutocorrect.exe --check-sentence load the sentence model once and say how it went
//!   WinAutocorrect.exe --check-update  the running one checks for a new version now (and installs it)
//!   WinAutocorrect.exe --after-update PID  (the updater's restart: waits for PID to quit first)
//!   WinAutocorrect.exe --verbose       log every decision's timing (never the text)
//!   WinAutocorrect.exe --help

#![cfg_attr(windows, windows_subsystem = "windows")]

const USAGE: &str = "WinAutocorrect [--tray] [--quit] [--toggle] [--settings] [--settings-only [PAGE]] [--download-data] [--check-sentence] [--check-update] [--verbose] [--help]
  --tray           start hidden (what the Run key uses)
  --quit           quit the running instance
  --toggle         turn the running instance on or off
  --settings       open the running instance's settings window
  --settings-only  the settings window alone, no hook / tray / hotkey (PAGE: general, correction,
                   languages, words, apps, shortcuts, privacy, advanced)
  --download-data  download the engine data (data_url, or this project's release), then the
                   sentence model when the sentence check is on and it is missing, and exit
  --check-sentence load the sentence model once, predict a word, say where and how fast, exit
  --check-update   the running instance checks for a new version now and installs it
  --verbose        log timings of every decision (never the text typed)
";

#[cfg(windows)]
fn attach_console() {
    use windows::Win32::System::Console::*;
    unsafe {
        let has = GetStdHandle(STD_ERROR_HANDLE).map(|h| !h.is_invalid() && !h.0.is_null()).unwrap_or(false);
        if !has {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(windows)]
fn main() {
    use winautocorrect::sys::single;
    use winautocorrect::{app, log};
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    if has("--help") || has("-h") {
        attach_console();
        print!("{USAGE}");
        return;
    }
    let verbose = has("--verbose") || has("-v");
    if has("--settings-only") {
        // (no single-instance check: it runs beside the resident app, with its own hook-less engine)
        let page = args.iter().position(|a| a == "--settings-only").and_then(|i| args.get(i + 1)).and_then(|w| winautocorrect::ui::settings::Page::from_word(w));
        let code = app::run(app::Options { start_hidden: false, verbose, settings_only: true, page });
        std::process::exit(code);
    }
    if has("--download-data") {
        attach_console();
        log::init(verbose, false);
        match winautocorrect::sys::download::run_blocking() {
            Ok(dir) => {
                eprintln!("data downloaded to {}", dir.display());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("download failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if has("--check-sentence") {
        attach_console();
        log::init(verbose, false);
        let gpu = winautocorrect::settings::Settings::load().second_look_gpu;
        match winautocorrect::second_look::check(gpu) {
            Ok(line) => {
                log!("{line}");
                eprintln!("{line}");
                std::process::exit(0);
            }
            Err(e) => {
                log!("--check-sentence: {e}");
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
    if has("--quit") || has("--toggle") || has("--settings") || has("--check-update") {
        attach_console();
        log::init(verbose, false);
        let (what, ok) = if has("--quit") {
            ("quit", single::quit_running())
        } else if has("--toggle") {
            ("toggle", single::toggle_running())
        } else if has("--check-update") {
            ("check-update", single::check_update_running())
        } else {
            ("settings", single::settings_running())
        };
        log!("--{what}: {}", if ok { "sent to the running instance" } else { "no running instance" });
        std::process::exit(if ok { 0 } else { 1 });
    }
    if let Some(pid) = args.iter().position(|a| a == "--after-update").and_then(|i| args.get(i + 1)).and_then(|p| p.parse::<u32>().ok()) {
        // (the version this one replaced is quitting: wait for it to let go of the lock)
        winautocorrect::sys::update::wait_for(pid);
    }
    if !single::acquire() {
        log::init(verbose, false);
        log!("already running: waking it");
        single::settings_running();
        return;
    }
    let code = app::run(app::Options { start_hidden: has("--tray"), verbose, settings_only: false, page: None });
    std::process::exit(code);
}

#[cfg(not(windows))]
fn main() {
    print!("{USAGE}");
    eprintln!("WinAutocorrect runs on Windows only.");
}
