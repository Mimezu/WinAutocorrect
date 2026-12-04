//! A tiny logger (WowHelper's): `%LOCALAPPDATA%\WinAutocorrect\WinAutocorrect.log` plus stderr.
//! Each start begins a new log and keeps the last 20; a log past 8 MB rotates too. Lines carry
//! the UTC time; each file opens with the UTC date, and a new day writes it again.
//! Rule: never a typed character, a word, or field text. Counts, names of apps, timings only.
//! Pure parts (tested): rotation, the date line, the civil date.

use std::io::Write;
use std::sync::Mutex;

/// The open log, its length, and the UTC day its last date line said (0: none yet).
static FILE: Mutex<Option<(std::fs::File, u64, u64)>> = Mutex::new(None);
thread_local! {
    /// This thread holds the log's lock (the panic hook must not take it again).
    static IN_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub const KEEP: usize = 20;
const CAP: u64 = 8 << 20;
static VERBOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn path() -> std::path::PathBuf {
    crate::settings::data_dir().join("WinAutocorrect.log")
}

/// `fresh`: this run is the app itself (a new log, the old ones rotated); else a one-shot
/// command (`--quit`, a second start while one runs): it appends.
pub fn init(verbose: bool, fresh: bool) {
    set_verbose(verbose);
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = if fresh {
        open_rotated(&p)
    } else {
        let n = std::fs::metadata(&p).map_or(0, |m| m.len());
        std::fs::OpenOptions::new().create(true).append(true).open(&p).ok().map(|f| (f, n, 0))
    };
    hook_panics();
}

pub fn set_verbose(on: bool) {
    VERBOSE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// A panic goes in the log too (the tray exe has no console), then on to the usual hook.
fn hook_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    ONCE.call_once(|| {
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !IN_WRITE.with(|w| w.get()) && SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
                let thread = std::thread::current();
                let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
                let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
                write(&format!("panic in thread {}: {msg} ({at})", thread.name().unwrap_or("?")));
            }
            usual(info);
        }));
    });
}

/// WinAutocorrect.log -> .1, .1 -> .2 .. (the oldest dropped), then a fresh log.
fn rotate(p: &std::path::Path) {
    let n = |i: usize| p.with_extension(format!("log.{i}"));
    let _ = std::fs::remove_file(n(KEEP));
    for i in (1..KEEP).rev() {
        let _ = std::fs::rename(n(i), n(i + 1));
    }
    let _ = std::fs::rename(p, n(1));
}

fn open_rotated(p: &std::path::Path) -> Option<(std::fs::File, u64, u64)> {
    if std::fs::metadata(p).is_ok_and(|m| m.len() > 0) {
        rotate(p);
    }
    std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(p).ok().map(|f| (f, 0, 0))
}

pub fn verbose() -> bool {
    VERBOSE.load(std::sync::atomic::Ordering::Relaxed)
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn stamp(s: u128) -> String {
    let ms = s % 1000;
    let t = s / 1000;
    format!("{:02}:{:02}:{:02}.{:03}Z", (t / 3600) % 24, (t / 60) % 60, t % 60, ms)
}

/// Unix seconds -> (year, month, day) in UTC (Howard Hinnant's civil_from_days).
pub fn utc_civil(secs: i64) -> (i64, u32, u32) {
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn date_line(ms: u128) -> String {
    let (y, m, d) = utc_civil((ms / 1000) as i64);
    format!("{} date {y:04}-{m:02}-{d:02} (UTC)\n", stamp(ms))
}

pub fn write(msg: &str) {
    let ms = now_ms();
    let line = format!("{} {}\n", stamp(ms), msg);
    let _ = std::io::stderr().write_all(line.as_bytes());
    let mut g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    IN_WRITE.with(|w| w.set(true));
    struct Out;
    impl Drop for Out {
        fn drop(&mut self) {
            IN_WRITE.with(|w| w.set(false));
        }
    }
    let _out = Out;
    if g.as_ref().is_some_and(|f| f.1 > CAP) {
        *g = None;
        *g = open_rotated(&path());
    }
    if let Some((f, n, day)) = g.as_mut() {
        let today = (ms / 86_400_000) as u64;
        if *day != today {
            *day = today;
            let d = date_line(ms);
            let _ = f.write_all(d.as_bytes());
            *n += d.len() as u64;
        }
        let _ = f.write_all(line.as_bytes());
        *n += line.len() as u64;
    }
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log::write(&format!($($t)*)) };
}

#[macro_export]
macro_rules! vlog {
    ($($t:tt)*) => { if $crate::log::verbose() { $crate::log::write(&format!($($t)*)) } };
}

#[cfg(test)]
mod tests {
    #[test]
    fn rotation_keeps_the_last_twenty() {
        let dir = std::env::temp_dir().join(format!("winautocorrect-logtest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("WinAutocorrect.log");
        for run in 0..25 {
            let (mut f, _, _) = super::open_rotated(&p).unwrap();
            std::io::Write::write_all(&mut f, format!("run {run}\n").as_bytes()).unwrap();
        }
        let read = |s: &str| std::fs::read_to_string(dir.join(s)).unwrap();
        assert_eq!(read("WinAutocorrect.log"), "run 24\n");
        assert_eq!(read("WinAutocorrect.log.1"), "run 23\n");
        assert_eq!(read("WinAutocorrect.log.20"), "run 4\n");
        assert!(!dir.join("WinAutocorrect.log.21").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_date_line_has_the_logs_shape() {
        assert_eq!(super::date_line(1_796_256_001_250), "00:00:01.250Z date 2026-12-03 (UTC)\n");
        assert_eq!(super::utc_civil(0), (1970, 1, 1));
        assert_eq!(super::utc_civil(951_782_400), (2000, 2, 29));
    }
}
