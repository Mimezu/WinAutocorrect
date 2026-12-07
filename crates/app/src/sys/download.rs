//! The data download, on a worker thread: fetch `data-manifest.json` from the base URL (the
//! `data_url` setting), download each missing or mismatched file to `<name>.part` under
//! `%LOCALAPPDATA%\WinAutocorrect\data` (resumed with a `Range` request when a part is
//! already there), decompress `.zst` assets, verify the SHA-256, rename atomically. Progress
//! goes to `Shared::download` and the tray tooltip; `Cmd::DataReady` tells the engine thread
//! to load the engine when everything is in place, no restart needed. Then, when wanted, the
//! sentence model the same way (`sentence-manifest.json` of the same release, into
//! `%LOCALAPPDATA%\WinAutocorrect\sentence`, about 620 MB); `Cmd::ModelReady` starts the
//! second look. Correcting starts as soon as the dictionaries are in, before the model.
//! Doc: docs/APP.md "Engine data".

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::core::{Cmd, Shared};
use crate::data::{self, Manifest};
use crate::settings::data_dir;
use crate::sys::http;
use crate::{log, vlog};

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Idle,
    Running,
    Done,
    Failed(String),
}

/// What the tray shows.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub state: State,
    /// The file being transferred and its bytes.
    pub file: String,
    pub done: u64,
    pub total: u64,
    pub files_done: usize,
    pub files_total: usize,
}

impl Progress {
    /// One line for the tooltip.
    pub fn words(&self) -> Option<String> {
        match &self.state {
            State::Idle => None,
            State::Running => {
                let mb = |b: u64| b as f64 / 1_048_576.0;
                Some(if self.total > 0 { format!("Downloading {} ({:.1} / {:.1} MB, file {}/{})", self.file, mb(self.done), mb(self.total), self.files_done + 1, self.files_total) } else { format!("Downloading {} (file {}/{})", self.file, self.files_done + 1, self.files_total) })
            }
            State::Done => Some("Download complete".into()),
            State::Failed(e) => Some(format!("Download failed: {e}")),
        }
    }
}

static RUNNING: AtomicBool = AtomicBool::new(false);

/// The folder the download fills.
pub fn target_dir() -> PathBuf {
    data_dir().join("data")
}

/// The folder the sentence model download fills (`second_look::model_files_for` looks there).
pub fn model_dir() -> PathBuf {
    data_dir().join("sentence")
}

/// The sentence check is on and its model is nowhere to be found.
pub fn model_wanted(s: &crate::settings::Settings) -> bool {
    s.sentence_check && s.typos && crate::second_look::model_files_for(s.second_look_gpu).is_none()
}

/// Start the download (one at a time), from `data_url` or the project's release: the
/// dictionaries when `data`, then the sentence model when `model`.
pub fn start(shared: Arc<Shared>, data: bool, model: bool) {
    let url = shared.settings.lock().map(|s| s.effective_data_url()).unwrap_or_else(|_| crate::settings::DEFAULT_DATA_URL.to_string());
    if !(data || model) || RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::Builder::new()
        .name("download".into())
        .spawn(move || {
            let mut failed = None;
            if data {
                match run(&shared, &url, data::MANIFEST_NAME, &target_dir()) {
                    Ok(()) => {
                        log!("download: dictionaries complete");
                        shared.send(Cmd::DataReady);
                    }
                    Err(e) => failed = Some(("Download failed", e)),
                }
            }
            if model && failed.is_none() {
                match run(&shared, &url, data::SENTENCE_MANIFEST_NAME, &model_dir()) {
                    Ok(()) => {
                        log!("download: sentence model complete");
                        shared.send(Cmd::ModelReady);
                    }
                    Err(e) => failed = Some(("Sentence model download failed", e)),
                }
            }
            RUNNING.store(false, Ordering::Release);
            match failed {
                None => set(&shared, |p| p.state = State::Done),
                Some((title, e)) => {
                    log!("download failed: {e}");
                    shared.toast(title, &format!("{e}. It resumes at the next start, or from the tray's Download data…"));
                    set(&shared, |p| p.state = State::Failed(e));
                }
            }
            shared.refresh_tray();
        })
        .ok();
}

/// `--download-data`: the same download on this thread, without the tray (scripted installs,
/// tests): the dictionaries, then the sentence model when wanted. Returns the folder it filled.
pub fn run_blocking() -> Result<PathBuf, String> {
    let shared = Arc::new(Shared::new(crate::settings::Settings::load()));
    let (url, model) = {
        let s = shared.settings.lock().unwrap_or_else(|e| e.into_inner());
        (s.effective_data_url(), model_wanted(&s))
    };
    log!("download: from {url}");
    run(&shared, &url, data::MANIFEST_NAME, &target_dir())?;
    if model {
        run(&shared, &url, data::SENTENCE_MANIFEST_NAME, &model_dir())?;
    }
    Ok(target_dir())
}

fn set(shared: &Shared, f: impl FnOnce(&mut Progress)) {
    let mut p = shared.download.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut p);
}

fn run(shared: &Arc<Shared>, base: &str, manifest_name: &str, dir: &Path) -> Result<(), String> {
    set(shared, |p| *p = Progress { state: State::Running, file: manifest_name.into(), ..Default::default() });
    shared.refresh_tray();
    let r = http::get(&format!("{base}/{manifest_name}"), &[], 30_000)?;
    if !r.ok() {
        return Err(format!("{manifest_name}: {}", r.error()));
    }
    let manifest = Manifest::from_json(&r.text())?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let needed: Vec<_> = manifest.needed(dir).into_iter().cloned().collect();
    log!("download: {manifest_name} {}, {} of {} files needed ({:.1} MB)", manifest.version, needed.len(), manifest.files.len(), needed.iter().map(|f| f.transfer_bytes()).sum::<u64>() as f64 / 1_048_576.0);
    let n = needed.len();
    for (i, f) in needed.iter().enumerate() {
        set(shared, |p| {
            p.file = f.name.clone();
            p.done = 0;
            p.total = f.transfer_bytes();
            p.files_done = i;
            p.files_total = n;
        });
        shared.refresh_tray();
        fetch_one(shared, base, dir, f)?;
    }
    // the manifest itself, for the record
    let _ = crate::settings::atomic_write(&dir.join(manifest_name), manifest.to_json().as_bytes());
    set(shared, |p| {
        p.files_done = n;
        p.done = p.total;
    });
    Ok(())
}

fn fetch_one(shared: &Arc<Shared>, base: &str, dir: &Path, f: &data::FileEntry) -> Result<(), String> {
    let final_path = dir.join(&f.name);
    if let Some(parent) = final_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let asset = f.asset_name();
    let part = dir.join(format!("{asset}.part"));
    let url = format!("{base}/{asset}");
    let want = f.transfer_bytes();
    // resume what is there, unless it is already too long (a different file)
    let mut have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have > want {
        let _ = std::fs::remove_file(&part);
        have = 0;
    }
    if have < want {
        let t0 = Instant::now();
        let mut last = Instant::now() - Duration::from_secs(1);
        let shared2 = shared.clone();
        let mut progress = |done: u64, _total: u64| {
            if last.elapsed() >= Duration::from_millis(250) {
                last = Instant::now();
                set(&shared2, |p| p.done = done);
                shared2.refresh_tray();
            }
        };
        let len = http::get_to_file(&url, &part, have, 60_000, &mut progress)?;
        vlog!("download: {} {} bytes in {:.1} s", asset, len, t0.elapsed().as_secs_f64());
        if len != want {
            return Err(format!("{}: got {len} bytes, expected {want}", f.name));
        }
    }
    // decompress (or not), verify, rename
    let tmp = dir.join(format!("{asset}.tmp"));
    if f.zst_bytes.is_some() {
        data::decompress_zst(&part, &tmp).map_err(|e| format!("{}: {e}", f.name))?;
    } else {
        std::fs::rename(&part, &tmp).map_err(|e| format!("{}: {e}", f.name))?;
    }
    let ok = std::fs::metadata(&tmp).map(|m| m.len()).ok() == Some(f.bytes) && data::sha256_file(&tmp).ok().as_deref() == Some(f.sha256.as_str());
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&part);
        return Err(format!("{}: checksum mismatch (downloaded again next time)", f.name));
    }
    let _ = std::fs::remove_file(&final_path);
    std::fs::rename(&tmp, &final_path).map_err(|e| format!("{}: {e}", f.name))?;
    let _ = std::fs::remove_file(&part);
    log!("download: {} ok", f.name);
    Ok(())
}
