//! The user's files: `words.txt` (the user list: `word`, `Word!`, `typed => intended`; plain
//! text on purpose so it can be edited by hand, SPEC §6.2) and `learned.dat`
//! (`Personal::learned_text()` encrypted with DPAPI, so what the app learned from the user's
//! typing never sits in clear on disk). Saves are debounced; `words.txt` is reloaded when its
//! modification time changes (checked at most every 5 s while typing; no watcher thread).
//! Pure parts (tested): the file format with a plain cipher, the debounce, the watch.
//! Doc: docs/APP.md.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::settings::{data_dir, writer};

const MAGIC: &[u8] = b"WACL1\n";

/// Encrypts the learned data at rest (DPAPI on Windows, identity in tests).
pub trait Cipher {
    fn protect(&self, plain: &[u8]) -> Option<Vec<u8>>;
    fn unprotect(&self, enc: &[u8]) -> Option<Vec<u8>>;
}

/// No encryption (tests, and non-Windows builds).
pub struct Plain;

impl Cipher for Plain {
    fn protect(&self, plain: &[u8]) -> Option<Vec<u8>> {
        Some(plain.to_vec())
    }
    fn unprotect(&self, enc: &[u8]) -> Option<Vec<u8>> {
        Some(enc.to_vec())
    }
}

pub fn words_path() -> PathBuf {
    data_dir().join("words.txt")
}

pub fn learned_path() -> PathBuf {
    data_dir().join("learned.dat")
}

/// The phrase tables for suggestions (`Phrases::to_text()`), encrypted like `learned.dat`.
pub fn phrases_path() -> PathBuf {
    data_dir().join("phrases.dat")
}

/// The user list text; empty when the file is missing.
pub fn load_words(path: &Path) -> String {
    std::fs::read_to_string(path).map(|s| s.trim_start_matches('\u{FEFF}').to_string()).unwrap_or_default()
}

/// Save the user list (through the writer thread).
pub fn save_words(path: &Path, text: &str) {
    writer().save(path.to_path_buf(), text.as_bytes().to_vec());
}

/// The bytes of `learned.dat` for this text: a magic line, then the cipher's output.
pub fn learned_bytes(text: &str, cipher: &dyn Cipher) -> Option<Vec<u8>> {
    let mut out = MAGIC.to_vec();
    out.extend(cipher.protect(text.as_bytes())?);
    Some(out)
}

/// Encrypt `plaintext` with DPAPI (called on the writer thread so the engine thread never waits on LSASS).
pub fn learned_bytes_dpapi(plaintext: &[u8]) -> Option<Vec<u8>> {
    let mut out = MAGIC.to_vec();
    out.extend(crate::sys::secret::Dpapi.protect(plaintext)?);
    Some(out)
}

/// Read `learned.dat` back; `None` when missing, from another account, or damaged.
pub fn load_learned(path: &Path, cipher: &dyn Cipher) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let enc = bytes.strip_prefix(MAGIC)?;
    String::from_utf8(cipher.unprotect(enc)?).ok()
}

pub fn save_learned(path: &Path, text: &str, cipher: &dyn Cipher) -> bool {
    match learned_bytes(text, cipher) {
        Some(b) => {
            writer().save(path.to_path_buf(), b);
            true
        }
        None => false,
    }
}

/// Save now and wait (quit).
pub fn save_learned_now(path: &Path, text: &str, cipher: &dyn Cipher) -> Result<(), String> {
    let b = learned_bytes(text, cipher).ok_or_else(|| "could not encrypt the learned data".to_string())?;
    writer().save_and_wait(path.to_path_buf(), b)
}

/// Queue DPAPI encryption + atomic write on the writer thread (non-blocking for engine thread).
pub fn save_learned_async(path: &Path, text: &str) {
    writer().save_encrypted(path.to_path_buf(), text.as_bytes().to_vec());
}

/// DPAPI-encrypt and write synchronously on the writer thread (shutdown / Forget / ImportNames).
pub fn save_learned_now_dpapi(path: &Path, text: &str) -> Result<(), String> {
    writer().save_encrypted_and_wait(path.to_path_buf(), text.as_bytes().to_vec())
}

/// Coalesces a burst of changes into one save: quiet for `quiet_ms`, or `max_ms` after the
/// first unsaved change.
#[derive(Clone, Debug, Default)]
pub struct Debounce {
    first: Option<u64>,
    last: u64,
    pub quiet_ms: u64,
    pub max_ms: u64,
}

impl Debounce {
    pub fn new(quiet_ms: u64, max_ms: u64) -> Debounce {
        Debounce { first: None, last: 0, quiet_ms, max_ms }
    }

    pub fn mark(&mut self, now: u64) {
        if self.first.is_none() {
            self.first = Some(now);
        }
        self.last = now;
    }

    pub fn dirty(&self) -> bool {
        self.first.is_some()
    }

    /// True once, when it is time to save; the state is cleared.
    pub fn take_due(&mut self, now: u64) -> bool {
        let Some(first) = self.first else { return false };
        if now.saturating_sub(self.last) >= self.quiet_ms || now.saturating_sub(first) >= self.max_ms {
            self.first = None;
            return true;
        }
        false
    }

    /// Anything unsaved (quit).
    pub fn take_any(&mut self) -> bool {
        self.first.take().is_some()
    }
}

/// Reloads a hand-edited file: looks at its modification time at most every `every_ms`.
#[derive(Clone, Debug)]
pub struct FileWatch {
    path: PathBuf,
    mtime: Option<SystemTime>,
    last_check: Option<u64>,
    pub every_ms: u64,
}

impl FileWatch {
    /// Starts from the file's current state (what was just loaded).
    pub fn new(path: PathBuf, every_ms: u64) -> FileWatch {
        let mtime = mtime_of(&path);
        FileWatch { path, mtime, last_check: None, every_ms }
    }

    /// True when the file changed since the last look (and it is time to look).
    pub fn changed(&mut self, now: u64) -> bool {
        if self.last_check.is_some_and(|t| now.saturating_sub(t) < self.every_ms) {
            return false;
        }
        self.last_check = Some(now);
        let m = mtime_of(&self.path);
        if m != self.mtime {
            self.mtime = m;
            return true;
        }
        false
    }

    /// The app itself wrote the file: remember its new time without a reload.
    pub fn written(&mut self) {
        self.mtime = mtime_of(&self.path);
    }
}

fn mtime_of(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).ok().and_then(|m| m.modified().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learned_data_round_trips_through_the_cipher_and_refuses_strangers() {
        let text = "# WinAutocorrect learned data\nW\tThorne\t0\treverted\t2\t1\t2\t\n";
        let b = learned_bytes(text, &Plain).unwrap();
        assert!(b.starts_with(MAGIC));
        let p = data_dir().join("learned-test.dat");
        std::fs::write(&p, &b).unwrap();
        assert_eq!(load_learned(&p, &Plain).as_deref(), Some(text));
        std::fs::write(&p, b"not ours").unwrap();
        assert_eq!(load_learned(&p, &Plain), None);
        assert_eq!(load_learned(&data_dir().join("missing.dat"), &Plain), None);
        struct Broken;
        impl Cipher for Broken {
            fn protect(&self, _: &[u8]) -> Option<Vec<u8>> {
                None
            }
            fn unprotect(&self, _: &[u8]) -> Option<Vec<u8>> {
                None
            }
        }
        assert!(!save_learned(&p, text, &Broken), "a cipher failure never writes clear text");
    }

    #[test]
    fn words_load_without_a_bom_and_missing_means_empty() {
        let p = data_dir().join("words-test.txt");
        std::fs::write(&p, "\u{FEFF}Thrallmar\niOS!\n").unwrap();
        assert_eq!(load_words(&p), "Thrallmar\niOS!\n");
        assert_eq!(load_words(&data_dir().join("nope.txt")), "");
    }

    #[test]
    fn the_debounce_waits_for_quiet_but_not_forever() {
        let mut d = Debounce::new(5_000, 60_000);
        assert!(!d.take_due(0));
        d.mark(1_000);
        assert!(!d.take_due(3_000));
        d.mark(4_000);
        assert!(!d.take_due(8_000), "still typing");
        assert!(d.take_due(9_000), "quiet for 5 s");
        assert!(!d.take_due(20_000), "nothing new");
        for t in (10_000..=70_000).step_by(1_000) {
            d.mark(t);
            if d.take_due(t) {
                assert!(t >= 70_000, "the max latency fires at 60 s after the first change: {t}");
                break;
            }
        }
        d.mark(100_000);
        assert!(d.dirty() && d.take_any() && !d.dirty());
    }

    #[test]
    fn the_watch_sees_a_hand_edit_at_most_every_five_seconds() {
        let p = data_dir().join("watch-test.txt");
        std::fs::write(&p, "a").unwrap();
        let mut w = FileWatch::new(p.clone(), 5_000);
        assert!(!w.changed(0));
        let f = std::fs::File::create(&p).unwrap();
        f.set_modified(SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
        drop(f);
        assert!(!w.changed(1_000), "too soon to look");
        assert!(w.changed(6_000));
        assert!(!w.changed(12_000), "seen already");
        let f = std::fs::File::create(&p).unwrap();
        f.set_modified(SystemTime::now() + std::time::Duration::from_secs(10)).unwrap();
        drop(f);
        w.written();
        assert!(!w.changed(20_000), "our own write is not a change");
    }
}
