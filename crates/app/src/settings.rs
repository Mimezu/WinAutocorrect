//! Settings: one `settings.json` under `%LOCALAPPDATA%\WinAutocorrect` (Mosaic's store
//! pattern): serde with `#[serde(default)]` so old files load, no BOM, atomic writes, one
//! writer thread that coalesces bursts. Nothing personal is in it (the word lists have their
//! own files, docs/APP.md "Files on disk").
//! Pure parts (tested): defaults, round trip, the data folder, atomic writes, the writer.
//! Doc: docs/APP.md.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::apps::Rule;

pub const APP_NAME: &str = "WinAutocorrect";

/// The data folder. Tests get a throwaway folder; `WINAUTOCORRECT_DATA` overrides it.
pub fn data_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if cfg!(test) {
            let d = std::env::temp_dir().join(format!("winautocorrect-test-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&d);
            return d;
        }
        if let Some(d) = std::env::var_os("WINAUTOCORRECT_DATA") {
            let d = PathBuf::from(d);
            let _ = std::fs::create_dir_all(&d);
            return d;
        }
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let d = base.join(APP_NAME);
        let _ = std::fs::create_dir_all(&d);
        d
    })
    .clone()
}

/// Write via temp file + rename so a crash never leaves a torn file.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{id}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let mut created = false;
    let result = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        created = true;
        f.write_all(bytes)?;
        f.sync_data()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if created && result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TrayClick {
    #[default]
    Toggle,
    Pause,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EnglishVariant {
    #[default]
    Canadian,
    Us,
    Uk,
}

/// The key that takes the highlighted word in the suggestion bubble.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TakeKey {
    #[default]
    Tab,
    /// Right arrow (for fields where Tab moves to the next field).
    Right,
    TabOrRight,
}

/// The keys that move the bubble's highlight to another word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CycleKeys {
    /// Shift+Tab: the next word (wrapping).
    #[default]
    ShiftTab,
    /// Shift+Right the next word, Shift+Left the one before.
    ShiftLeftRight,
    /// Shift+Down the next word, Shift+Up the one before.
    ShiftUpDown,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GpuMode {
    #[default]
    Auto,
    Off,
    On,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    // General
    pub enabled: bool,
    pub start_with_windows: bool,
    /// The new default (on) was applied to this file: files written before 2026-12-15 hold the
    /// old default, off, whether or not anyone chose it.
    pub start_default_applied: bool,
    pub tray_click: TrayClick,
    pub incognito: bool,
    // Correction
    pub typos: bool,
    pub accents: bool,
    pub capitals: bool,
    pub sentence_capitals: bool,
    /// Reverts of the same correction before it is learned permanently (1-5).
    pub reverts_to_learn: u32,
    pub cross_language_accents: bool,
    /// How bold the corrections are (engine `Strength`).
    pub strength: engine::Strength,
    /// The second look: a local language model re-reads the last words with the words after
    /// them (their / there, it start -> starts). Needs the model files (`second_look.rs`).
    pub sentence_check: bool,
    /// The second look in French text too (less sure than in English).
    pub sentence_french: bool,
    /// GPU acceleration mode for the second look (Auto disables GPU when a game is foreground).
    pub second_look_gpu: GpuMode,
    /// The suggestion bubble: the end of the word being typed (Tab takes it).
    pub suggest: bool,
    /// ... and the next word after a space.
    pub suggest_next: bool,
    /// The bubble's keys.
    pub suggest_take: TakeKey,
    pub suggest_cycle: CycleKeys,
    /// Check the word against the field through UI Automation before correcting (Tier 1).
    pub uia_verify: bool,
    // Languages
    pub english: EnglishVariant,
    pub french: bool,
    /// "us", "us-intl", "azerty", or empty = from the active layout.
    pub layout_hint: String,
    // Apps
    pub rules: Vec<Rule>,
    // Shortcuts
    pub hotkey_toggle: String,
    pub hotkey_translate: String,
    // Engine data
    /// Base URL of the data package (a release's download folder); empty = DEFAULT_DATA_URL.
    pub data_url: String,
    /// Download the engine data by itself when it is missing at start (a fresh install).
    pub auto_download_data: bool,
    /// Install new versions by themselves (sys/update.rs): checked at start and every 6 hours,
    /// put in place once the user is away from the keyboard.
    pub auto_update: bool,
    // Advanced
    /// The hook turns the app off when its p99 stays over this for a minute (microseconds).
    pub auto_off_us: u32,
    /// Hold-and-replay safety valve (milliseconds).
    pub hold_abort_ms: u32,
    pub verbose_log: bool,
    // First run
    pub wow_import_offered: bool,
    /// The WoW install root the name import scans; empty = `C:\games\World of Warcraft`.
    pub wow_root: String,
    /// The settings window's own size (points), once resized.
    pub settings_size: Option<[f32; 2]>,
}

/// Where a fresh install downloads the engine data: the project's public `data` release.
pub const DEFAULT_DATA_URL: &str = "https://github.com/Mimezu/WinAutocorrect/releases/download/data";

impl Settings {
    /// The data package's base URL: the setting, or the project's release when it is empty.
    pub fn effective_data_url(&self) -> String {
        let u = self.data_url.trim().trim_end_matches('/');
        if u.is_empty() { DEFAULT_DATA_URL.to_string() } else { u.to_string() }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: true,
            start_with_windows: true,
            start_default_applied: false,
            tray_click: TrayClick::Toggle,
            incognito: false,
            typos: true,
            accents: true,
            capitals: true,
            sentence_capitals: true,
            reverts_to_learn: 2,
            cross_language_accents: true,
            strength: engine::Strength::Balanced,
            sentence_check: true,
            sentence_french: false,
            second_look_gpu: GpuMode::Auto,
            suggest: true,
            suggest_next: true,
            suggest_take: TakeKey::Tab,
            suggest_cycle: CycleKeys::ShiftTab,
            uia_verify: true,
            english: EnglishVariant::Canadian,
            french: true,
            layout_hint: String::new(),
            rules: vec![],
            hotkey_toggle: "Ctrl+Shift+Alt+K".into(),
            hotkey_translate: String::new(),
            data_url: String::new(),
            auto_download_data: true,
            auto_update: true,
            auto_off_us: 1000,
            hold_abort_ms: 40,
            verbose_log: false,
            wow_import_offered: false,
            wow_root: String::new(),
            settings_size: None,
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        data_dir().join("settings.json")
    }

    /// Returns the defaults on any error (a missing or damaged file), backing up corrupt files.
    pub fn load() -> Settings {
        let path = Self::path();
        let Ok(bytes) = std::fs::read(&path) else {
            return Settings::default();
        };
        let stripped = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        match serde_json::from_slice(stripped) {
            Ok(s) => s,
            Err(e) => {
                let bak = path.with_extension("json.corrupt.bak");
                let _ = std::fs::copy(&path, &bak);
                crate::log!("settings.json corrupt ({e}), backed up to {} and reset to defaults", bak.display());
                Settings::default()
            }
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Settings {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        serde_json::from_slice(bytes).unwrap_or_default()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    /// "Start with Windows" became the default after it shipped as off: turn it on once, then
    /// leave it to the user. True when the settings changed (and want saving).
    pub fn apply_start_default(&mut self) -> bool {
        if self.start_default_applied {
            return false;
        }
        self.start_default_applied = true;
        self.start_with_windows = true;
        true
    }

    /// Saved by the writer thread: the flush never holds up the engine thread.
    pub fn save(&self) {
        writer().save(Self::path(), self.to_bytes());
    }

    /// The revert count is a setting with a range.
    pub fn reverts(&self) -> u32 {
        self.reverts_to_learn.clamp(1, 5)
    }

    pub fn filter(&self) -> crate::typing::Filter {
        crate::typing::Filter { typos: self.typos, accents: self.accents, capitals: self.capitals, sentence_capitals: self.sentence_capitals }
    }
}

// --- the writer thread -----------------------------------------------------------------------

type Job = (PathBuf, Vec<u8>, bool, Option<Sender<Result<(), String>>>);

/// The one thread that writes files: in order, a burst of saves of the same file writes only
/// the newest, a failed atomic write falls back to a direct one.
pub struct Writer {
    tx: Mutex<Sender<Job>>,
}

impl Writer {
    pub fn start() -> Writer {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new().name("writer".into()).spawn(move || Self::run(rx)).expect("writer thread");
        Writer { tx: Mutex::new(tx) }
    }

    fn run(rx: Receiver<Job>) {
        while let Ok(first) = rx.recv() {
            let mut jobs: Vec<Job> = vec![first];
            while let Ok(next) = rx.try_recv() {
                jobs.push(next);
            }
            // (the newest bytes per path win; every ack of that path gets the result)
            while !jobs.is_empty() {
                let path = jobs[0].0.clone();
                let (mine, rest): (Vec<Job>, Vec<Job>) = jobs.into_iter().partition(|j| j.0 == path);
                jobs = rest;
                let (bytes, encrypt) = mine.last().map(|j| (j.1.clone(), j.2)).unwrap_or_default();
                let r = if encrypt {
                    match crate::store::learned_bytes_dpapi(&bytes) {
                        Some(enc) => write_file(&path, &enc),
                        None => Err(format!("{} could not be encrypted", path.display())),
                    }
                } else {
                    write_file(&path, &bytes)
                };
                for j in mine {
                    if let Some(ack) = j.3 {
                        let _ = ack.send(r.clone());
                    }
                }
            }
        }
    }

    pub fn save(&self, path: PathBuf, bytes: Vec<u8>) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send((path, bytes, false, None));
        }
    }

    /// Encrypt with DPAPI on the writer thread and save asynchronously.
    pub fn save_encrypted(&self, path: PathBuf, plaintext: Vec<u8>) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send((path, plaintext, true, None));
        }
    }

    /// Write now (after saves already asked for) and wait for the result: shutdown.
    pub fn save_and_wait(&self, path: PathBuf, bytes: Vec<u8>) -> Result<(), String> {
        let (ack, rx) = std::sync::mpsc::channel();
        self.tx.lock().map_err(|e| e.to_string())?.send((path, bytes, false, Some(ack))).map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    }

    /// Encrypt with DPAPI on the writer thread, write now, and wait for the result: shutdown.
    pub fn save_encrypted_and_wait(&self, path: PathBuf, plaintext: Vec<u8>) -> Result<(), String> {
        let (ack, rx) = std::sync::mpsc::channel();
        self.tx.lock().map_err(|e| e.to_string())?.send((path, plaintext, true, Some(ack))).map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match atomic_write(path, bytes) {
        Ok(()) => Ok(()),
        Err(e) => {
            crate::log!("NOT SAVED atomically {}: {e}", path.display());
            std::fs::write(path, bytes).map_err(|e2| {
                crate::log!("direct write failed too: {e2}");
                format!("{} could not be saved: {e}", path.display())
            })
        }
    }
}

/// The process-wide writer.
pub fn writer() -> &'static Writer {
    static W: OnceLock<Writer> = OnceLock::new();
    W.get_or_init(Writer::start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_use_a_throwaway_data_folder() {
        let d = data_dir();
        assert!(d.starts_with(std::env::temp_dir()), "{d:?}");
        if let Some(real) = std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join(APP_NAME)) {
            assert_ne!(d, real);
        }
    }

    #[test]
    fn old_and_damaged_files_load_as_defaults_and_a_bom_is_tolerated() {
        assert_eq!(Settings::from_bytes(b""), Settings::default());
        assert_eq!(Settings::from_bytes(b"{ not json"), Settings::default());
        let s = Settings::from_bytes(b"\xEF\xBB\xBF{\"enabled\": false, \"future_option\": 3}");
        assert!(!s.enabled);
        assert_eq!(s.reverts_to_learn, 2, "missing fields take their defaults");
        let r = Settings { reverts_to_learn: 9, ..Default::default() };
        assert_eq!(r.reverts(), 5);
    }

    #[test]
    fn start_with_windows_is_turned_on_once_and_then_left_alone() {
        assert!(Settings::default().start_with_windows);
        // (a file from before: off was the default, chosen or not)
        let mut s = Settings::from_bytes(b"{\"start_with_windows\": false}");
        assert!(!s.start_with_windows && !s.start_default_applied);
        assert!(s.apply_start_default());
        assert!(s.start_with_windows);
        // the user turns it off: the next starts leave it off
        s.start_with_windows = false;
        let mut s = Settings::from_bytes(&s.to_bytes());
        assert!(!s.apply_start_default());
        assert!(!s.start_with_windows);
    }

    #[test]
    fn settings_round_trip_without_a_bom() {
        let mut s = Settings::default();
        s.rules.push(Rule::exe("notepad.exe", crate::apps::Mode::Off, crate::apps::RuleKind::User));
        s.hotkey_toggle = "Ctrl+Shift+Alt+J".into();
        let b = s.to_bytes();
        assert!(b.starts_with(b"{"));
        assert_eq!(Settings::from_bytes(&b), s);
    }

    #[test]
    fn the_writer_writes_the_newest_bytes_and_atomic_writes_leave_no_temp_file() {
        let dir = data_dir();
        let p = dir.join("writer-test.json");
        let w = Writer::start();
        w.save(p.clone(), b"one".to_vec());
        w.save(p.clone(), b"two".to_vec());
        w.save_and_wait(p.clone(), b"three".to_vec()).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"three");
        let q = dir.join("atomic.txt");
        atomic_write(&q, b"x").unwrap();
        atomic_write(&q, b"y").unwrap();
        assert_eq!(std::fs::read(&q).unwrap(), b"y");
        let leftovers = std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().path().to_string_lossy().ends_with(".tmp")).count();
        assert_eq!(leftovers, 0);
    }
}
