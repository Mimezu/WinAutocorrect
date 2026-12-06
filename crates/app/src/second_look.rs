//! The sentence model's thread, the "second look" (docs/research/M3-sentence.md): after each word
//! the engine thread posts the text before the caret; this thread lets the local language model
//! (Qwen3-0.6B through llama.dll, `crates/sentence`) re-read the words that now have two words
//! after them, with context on both sides (their / there, it start → starts, tha → that). A fix
//! goes back to the engine thread as `Cmd::SentenceFix`, which types it only if the text from
//! the word to the caret is still what was read (`typing::Machine::sentence_fix`).
//!
//! Rules: it never blocks typing (its own thread, below normal priority, newest request only);
//! each word is read once with its right context (a mark of how far it has read, so skipped
//! requests leave no word unread), and again only after a pause; English only unless French is
//! switched on; nothing typed is logged, counts and timings only. The thread has its own engine
//! over the same data files, with the user's words mirrored from the engine thread.
//! Pure parts (tested): `model_files_in`, `rewrite`, `first_unread`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use engine::{DataSet, Engine, FieldKind, Layout, Params};
use sentence::words::{Word, split};
use sentence::{Config, Env, Llama, LlamaConfig, Reviewer};

use crate::core::{Cmd, Shared};
use crate::{log, vlog};

/// After this long without a new word, the last words are read too (`flush`).
const FLUSH_AFTER: Duration = Duration::from_millis(600);

/// What the engine thread posts after a word ended.
#[derive(Clone, Debug)]
pub struct Request {
    pub epoch: u64,
    pub abs0: usize,
    pub text: String,
    pub unknown: bool,
    pub field: FieldKind,
    pub layout: Layout,
    pub p_fr_prior: Option<f32>,
    pub app: Option<String>,
}

pub enum Job {
    Review(Request),
    /// The user's words (learned.dat as text, and words.txt), mirrored from the engine thread.
    Personal { learned: String, words: String },
    Params(Params),
    French(bool),
}

/// A fix for the engine thread: replace `old` (from absolute char `at` to the end of what was
/// read) with `new`. `pairs`: the words changed, typed → fixed.
#[derive(Clone, Debug)]
pub struct Fix {
    pub epoch: u64,
    pub at: usize,
    pub old: String,
    pub new: String,
    pub pairs: Vec<(String, String)>,
    /// The kinds, for the log (`Set`, `Agreement`…).
    pub kinds: String,
    pub t: Instant,
}

/// The engine thread's end; dropping it stops the thread (the model is unloaded).
pub struct Handle {
    tx: Sender<Job>,
}

impl Handle {
    pub fn send(&self, job: Job) {
        let _ = self.tx.send(job);
    }
}

/// `llama.dll` and a `.gguf` model in one folder (the published layout), or None.
pub fn model_files_in(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    if !dir.join("llama.dll").is_file() {
        return None;
    }
    let mut models: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gguf"))).collect();
    models.sort();
    Some((dir.to_path_buf(), models.into_iter().next()?))
}

/// Where the model is: `sentence\` beside the exe, then `%LOCALAPPDATA%\WinAutocorrect\sentence`,
/// then (an exe still in this repo's `target`) the M0 bench download in `spikes\bench\dl`.
pub fn model_files() -> Option<(PathBuf, PathBuf)> {
    let mut dirs: Vec<PathBuf> = vec![];
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent()
    {
        dirs.push(d.join("sentence"));
    }
    dirs.push(crate::settings::data_dir().join("sentence"));
    if let Some(found) = dirs.iter().find_map(|d| model_files_in(d)) {
        return Some(found);
    }
    let dl = crate::app::dev_repo()?.join("spikes").join("bench").join("dl");
    let (dlls, model) = (dl.join("llama-cpu").join("bin"), dl.join("model").join("Qwen3-0.6B-Q8_0.gguf"));
    (dlls.join("llama.dll").is_file() && model.is_file()).then_some((dlls, model))
}

/// `model_files()` found something (looked once: the settings window asks every frame).
pub fn model_installed() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| model_files().is_some())
}

/// Start the thread (it loads the model by itself). None when the model files are missing.
pub fn start(shared: Arc<Shared>, params: Params, french: bool) -> Option<Handle> {
    let Some((dlls, model)) = model_files() else {
        log!("sentence check: model not found (sentence\\ beside the exe or in the data folder)");
        return None;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("sentence".into())
        .spawn(move || run(shared, rx, dlls, model, params, french))
        .ok()?;
    Some(Handle { tx })
}

/// The first word of `range_end` words that starts at or after absolute char `upto` (and after
/// the `skip` bytes of an "unknown text" marker). `abs(b)` maps a byte offset to absolute chars.
pub fn first_unread(words: &[Word], range_end: usize, upto: usize, skip: usize, abs: impl Fn(usize) -> usize) -> usize {
    (0..range_end).find(|&i| words[i].start >= skip && abs(words[i].start) >= upto).unwrap_or(range_end)
}

/// `text[first..]` and the same with every fix applied (`fixes` in text order, byte spans).
pub fn rewrite(text: &str, fixes: &[sentence::Fix]) -> Option<(usize, String, String)> {
    let first = fixes.first()?.start;
    let mut new = String::new();
    let mut pos = first;
    for f in fixes {
        if f.start < pos || f.end > text.len() {
            return None;
        }
        new.push_str(&text[pos..f.start]);
        new.push_str(&f.to);
        pos = f.end;
    }
    new.push_str(&text[pos..]);
    Some((first, text[first..].to_string(), new))
}

struct State {
    shared: Arc<Shared>,
    params: Params,
    personal: Option<(String, String)>,
    engine: Option<Engine>,
    engine_tried: Option<Instant>,
    epoch: u64,
    /// Absolute char position up to which every word was read with its right context.
    upto: usize,
}

impl State {
    fn engine(&mut self) -> Option<&Engine> {
        if self.engine.is_none() && self.engine_tried.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
            self.engine_tried = Some(Instant::now());
            let dir = crate::app::engine_dir()?;
            match DataSet::load(&dir) {
                Ok(data) => {
                    let mut e = Engine::new(data, self.params.clone());
                    if let Some((learned, words)) = &self.personal {
                        e.personal_mut().load_learned(learned);
                        e.personal_mut().load_user_list(words);
                    }
                    e.on_session_start();
                    self.engine = Some(e);
                }
                Err(e) => log!("sentence check: engine data: {e}"),
            }
        }
        self.engine.as_ref()
    }

    fn set_personal(&mut self, learned: String, words: String) {
        if let Some(e) = &mut self.engine {
            e.reset_personal();
            e.personal_mut().load_learned(&learned);
            e.personal_mut().load_user_list(&words);
            e.on_session_start();
        }
        self.personal = Some((learned, words));
    }
}

fn below_normal() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

fn run(shared: Arc<Shared>, rx: Receiver<Job>, dlls: PathBuf, model: PathBuf, params: Params, french: bool) {
    below_normal();
    let t0 = Instant::now();
    let mut lc = LlamaConfig::new(&dlls, &model);
    lc.threads = std::thread::available_parallelism().map(|n| (n.get() / 2).clamp(2, 8) as i32).unwrap_or(4);
    let lm = match Llama::load(&lc) {
        Ok(lm) => lm,
        Err(e) => {
            log!("sentence check: the model did not load: {e}");
            return;
        }
    };
    log!("sentence check: model loaded in {:.0} ms ({} threads)", t0.elapsed().as_secs_f64() * 1e3, lc.threads);
    let mut cfg = Config::default();
    cfg.candidates.french = french;
    let mut reviewer = Reviewer::new(lm, cfg);
    let mut st = State { shared, params, personal: None, engine: None, engine_tried: None, epoch: u64::MAX, upto: 0 };
    let mut last: Option<Request> = None;
    let mut flushed = true;
    loop {
        let first = if flushed {
            match rx.recv() {
                Ok(j) => j,
                Err(_) => return,
            }
        } else {
            match rx.recv_timeout(FLUSH_AFTER) {
                Ok(j) => j,
                Err(RecvTimeoutError::Timeout) => {
                    flushed = true;
                    if let Some(r) = &last {
                        look(&mut st, &mut reviewer, r, true);
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        let mut newest = None;
        for job in std::iter::once(first).chain(rx.try_iter()) {
            match job {
                Job::Review(r) => newest = Some(r),
                Job::Personal { learned, words } => st.set_personal(learned, words),
                Job::Params(p) => {
                    if let Some(e) = &mut st.engine {
                        e.set_params(p.clone());
                    }
                    st.params = p;
                }
                Job::French(on) => reviewer.config_mut().candidates.french = on,
            }
        }
        if let Some(r) = newest {
            look(&mut st, &mut reviewer, &r, false);
            last = Some(r);
            flushed = false;
        }
    }
}

/// One look: the words due in `r` that were not read yet (`flush`: the last ones too, without
/// moving the mark, so they are read again once their right context exists).
fn look(st: &mut State, reviewer: &mut Reviewer<Llama>, r: &Request, flush: bool) {
    if r.epoch != st.epoch {
        st.epoch = r.epoch;
        st.upto = 0;
    }
    let marker = if r.unknown { ", " } else { "" };
    let text = format!("{marker}{}", r.text);
    let words = split(&text);
    let lag = reviewer.config().lag;
    let due = sentence::review::due(&words, lag, flush);
    let abs = |b: usize| r.abs0 + text[..b].chars().count().saturating_sub(marker.len());
    let start = first_unread(&words, due.end, st.upto, marker.len(), abs);
    if start >= due.end {
        return;
    }
    let (epoch, upto) = (st.epoch, st.upto);
    let shared = st.shared.clone();
    let Some(engine) = st.engine() else { return };
    let env = Env { field: r.field, layout: r.layout, p_fr_prior: r.p_fr_prior, window_words: None, app: r.app.as_deref() };
    let t = Instant::now();
    let fixes = reviewer.review_range(engine, &text, &env, start..due.end);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    if !flush {
        st.upto = upto.max(abs(words[due.end - 1].end));
    }
    vlog!("sentence check: {} words, {} looks in {ms:.0} ms{}, {} fixes", due.end - start, reviewer.looks.len(), if flush { " (pause)" } else { "" }, fixes.len());
    let Some((first, old, new)) = rewrite(&text, &fixes) else { return };
    let kinds = fixes.iter().map(|f| format!("{:?} +{:.1}", f.kind, f.margin)).collect::<Vec<_>>().join(", ");
    let pairs = fixes.into_iter().map(|f| (f.from, f.to)).collect();
    shared.send(Cmd::SentenceFix(Fix { epoch, at: abs(first), old, new, pairs, kinds, t: Instant::now() }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(text: &str, from: &str, to: &str) -> sentence::Fix {
        let start = text.find(from).unwrap();
        sentence::Fix { word_index: 0, from: from.into(), to: to.into(), margin: 1.0, kind: sentence::Kind::Set, start, end: start + from.len() }
    }

    #[test]
    fn the_rewrite_spans_from_the_first_fix_to_the_end() {
        let t = "so it start to work an their dog ";
        let f = [fix(t, "start", "starts"), fix(t, "their", "there")];
        let (first, old, new) = rewrite(t, &f).unwrap();
        assert_eq!(first, 6);
        assert_eq!(old, "start to work an their dog ");
        assert_eq!(new, "starts to work an there dog ");
        assert!(rewrite(t, &[]).is_none());
    }

    #[test]
    fn words_already_read_are_not_read_again() {
        let t = ", it start to work ";
        let w = split(t);
        let abs = |b: usize| 100 + t[..b].chars().count().saturating_sub(2);
        // the marker token is never a word to read
        assert_eq!(first_unread(&w, w.len(), 0, 2, abs), 1);
        // read up to the end of "start" (abs 100 + 8)
        assert_eq!(first_unread(&w, w.len(), 108, 2, abs), 3);
        assert_eq!(first_unread(&w, 2, 108, 2, abs), 2);
    }

    #[test]
    fn model_files_need_the_dll_and_a_gguf() {
        let dir = std::env::temp_dir().join(format!("winautocorrect-sent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(model_files_in(&dir).is_none());
        std::fs::write(dir.join("llama.dll"), b"").unwrap();
        assert!(model_files_in(&dir).is_none());
        std::fs::write(dir.join("Model.GGUF"), b"").unwrap();
        assert_eq!(model_files_in(&dir).unwrap().1, dir.join("Model.GGUF"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
