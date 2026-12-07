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

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use engine::{DataSet, Engine, FieldKind, Layout, Params};
use sentence::words::{Word, split};
use sentence::{Config, Env, Llama, LlamaConfig, Reviewer};

use crate::core::{Cmd, Shared};
use crate::settings::GpuMode;
use crate::{log, vlog};

/// After this long without a new word, the last words are read too (`flush`).
const FLUSH_AFTER: Duration = Duration::from_millis(600);
/// Brief spacebar pause before asking Qwen3 for next-word prediction.
const PREDICT_AFTER: Duration = Duration::from_millis(120);

/// Request for neural next-word prediction at a spacebar pause.
#[derive(Clone, Debug)]
pub struct SuggestReq {
    pub seq: u64,
    pub epoch: u64,
    pub before: String,
    pub prefix: String,
    pub p_fr: f32,
    pub fast: Vec<String>,
}

/// What the engine thread posts after a word ended.
#[derive(Clone, Debug)]
pub struct Request {
    pub epoch: u64,
    pub abs0: usize,
    pub text: String,
    pub unknown: bool,
    pub dirty_from: usize,
    pub field: FieldKind,
    pub layout: Layout,
    pub p_fr_prior: Option<f32>,
    pub app: Option<String>,
}

pub enum Job {
    Review(Request),
    Suggest(SuggestReq),
    /// The user's words (learned.dat as text, and words.txt), mirrored from the engine thread.
    Personal { learned: String, words: String },
    Params(Params),
    French(bool),
    GpuMode(GpuMode),
    InGame(bool),
    Reverted(String, String),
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

/// Whether the Vulkan backend DLL is present in `dir`.
pub fn has_vulkan_dll(dir: &Path) -> bool {
    dir.join("ggml-vulkan.dll").is_file()
}

/// Where the model is: `sentence\` beside the exe, then `%LOCALAPPDATA%\WinAutocorrect\sentence`,
/// then (an exe still in this repo's `target`) the M0 bench download in `spikes\bench\dl`.
pub fn model_files_for(gpu: GpuMode) -> Option<(PathBuf, PathBuf)> {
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
    let model = dl.join("model").join("Qwen3-0.6B-Q8_0.gguf");
    if !model.is_file() {
        return None;
    }
    if gpu != GpuMode::Off {
        let vk = dl.join("llama-vulkan").join("bin");
        if vk.join("llama.dll").is_file() && has_vulkan_dll(&vk) {
            return Some((vk, model));
        }
    }
    let cpu = dl.join("llama-cpu").join("bin");
    cpu.join("llama.dll").is_file().then_some((cpu, model))
}

pub fn model_files() -> Option<(PathBuf, PathBuf)> {
    model_files_for(GpuMode::Auto)
}

/// `model_files()` found something (the settings window asks every frame: found stays found,
/// missing is looked at again every 5 s, so a finished download shows).
pub fn model_installed() -> bool {
    static SEEN: std::sync::Mutex<(bool, Option<Instant>)> = std::sync::Mutex::new((false, None));
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.0 && seen.1.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) {
        *seen = (model_files().is_some(), Some(Instant::now()));
    }
    seen.0
}

/// `--check-sentence`: find the model, load it the way the app would, predict one next word.
/// The line says where it is, on what backend, and how long it took.
pub fn check(gpu: GpuMode) -> Result<String, String> {
    let (dlls, model) = model_files_for(gpu).ok_or("the sentence model is not installed (sentence\\ beside the exe or in the data folder)")?;
    let vulkan = has_vulkan_dll(&dlls);
    let t0 = Instant::now();
    let (mut r, on_gpu) = load_reviewer(&dlls, &model, wanted(vulkan, gpu, false) == Backend::Gpu, false)?;
    let load_ms = t0.elapsed().as_secs_f64() * 1e3;
    let t1 = Instant::now();
    let words = r.predict_next("I would like to thank you for your ", 0.0, 2, 3);
    Ok(format!(
        "sentence model OK: {} on {} (loaded in {load_ms:.0} ms, a prediction in {:.0} ms, {} words; C++ runtime {})",
        dlls.display(),
        if on_gpu { "Vulkan GPU" } else { "CPU" },
        t1.elapsed().as_secs_f64() * 1e3,
        words.len(),
        module_path("msvcp140.dll").unwrap_or_else(|| "not loaded".into())
    ))
}

/// Where a loaded DLL came from (`--check-sentence`: the bundled C++ runtime, or the system's).
fn module_path(name: &str) -> Option<String> {
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    use windows::core::PCWSTR;
    let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let h = unsafe { GetModuleHandleW(PCWSTR(w.as_ptr())) }.ok()?;
    let mut buf = [0u16; 512];
    let n = unsafe { GetModuleFileNameW(Some(h), &mut buf) } as usize;
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// Start the thread (it loads the model by itself). None when the model files are missing.
pub fn start(shared: Arc<Shared>, params: Params, french: bool, gpu_mode: GpuMode, in_game: bool) -> Option<Handle> {
    let Some((dlls, model)) = model_files_for(gpu_mode) else {
        log!("sentence check: model not found (sentence\\ beside the exe or in the data folder)");
        return None;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("sentence".into())
        .spawn(move || run(shared, rx, dlls, model, params, french, gpu_mode, in_game))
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
    reverted: HashSet<(String, String)>,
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

/// Which model should be in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    /// None kept (a game in front, the GPU left to it): the CPU model is loaded only when a
    /// look is asked for.
    Idle,
    Cpu,
    Gpu,
}

/// Leaving a game: this long in other windows before the GPU model loads (an alt-tab through
/// the desktop and back loads nothing).
const SETTLE_OUT: Duration = Duration::from_secs(2);
/// A game in front: this long before the GPU model is freed (a quick look at another window
/// and back keeps it).
const SETTLE_IN: Duration = Duration::from_secs(30);

fn wanted(vulkan: bool, gpu_mode: GpuMode, in_game: bool) -> Backend {
    match gpu_mode {
        GpuMode::On if vulkan => Backend::Gpu,
        GpuMode::Auto if in_game => Backend::Idle,
        GpuMode::Auto if vulkan => Backend::Gpu,
        _ => Backend::Cpu,
    }
}

fn settle(to: Backend) -> Duration {
    if to == Backend::Idle { SETTLE_IN } else { SETTLE_OUT }
}

/// What to do once `to` has been wanted for its settle time, with `loaded` in memory: None
/// keeps it; Some(None) frees it; Some(Some(gpu)) loads that backend.
fn change(loaded: Option<bool>, to: Backend) -> Option<Option<bool>> {
    match (loaded, to) {
        // (idle: only the GPU model is given back; a CPU one loaded for a look in the game stays)
        (Some(true), Backend::Idle) => Some(None),
        (_, Backend::Idle) => None,
        (Some(g), b) if g == (b == Backend::Gpu) => None,
        (_, b) => Some(Some(b == Backend::Gpu)),
    }
}

/// The reviewer, and whether it is on the GPU (a failed Vulkan load falls back to the CPU).
fn load_reviewer(dlls: &Path, model: &Path, use_gpu: bool, french: bool) -> Result<(Reviewer<Llama>, bool), String> {
    let t0 = Instant::now();
    let mut lc = LlamaConfig::new(dlls, model);
    lc.threads = std::thread::available_parallelism().map(|n| (n.get() / 2).clamp(2, 8) as i32).unwrap_or(4);
    lc.gpu_layers = if use_gpu { None } else { Some(0) };
    let lm = match Llama::load(&lc) {
        Ok(lm) => lm,
        Err(e) if use_gpu => {
            log!("sentence check: Vulkan load failed ({e}), falling back to CPU");
            lc.gpu_layers = Some(0);
            Llama::load(&lc)?
        }
        Err(e) => return Err(e),
    };
    let backend = if lc.gpu_layers.is_none() { "Vulkan GPU" } else { "CPU" };
    log!("sentence check: model loaded in {:.0} ms ({backend}, {} threads)", t0.elapsed().as_secs_f64() * 1e3, lc.threads);
    let mut cfg = Config::default();
    cfg.candidates.french = french;
    Ok((Reviewer::new(lm, cfg), lc.gpu_layers.is_none()))
}

/// The model in memory, loaded and freed as the foreground goes in and out of games.
struct Model {
    dlls: PathBuf,
    path: PathBuf,
    vulkan: bool,
    /// (the reviewer, on the GPU)
    loaded: Option<(Reviewer<Llama>, bool)>,
    /// What is wanted, and since when.
    want: Backend,
    since: Instant,
}

impl Model {
    fn load(&mut self, gpu: bool, french: bool, why: &str) -> bool {
        self.loaded = None;
        match load_reviewer(&self.dlls, &self.path, gpu, french) {
            Ok((r, gpu)) => {
                self.loaded = Some((r, gpu));
                log!("sentence check: on {} ({why})", if gpu { "Vulkan GPU" } else { "CPU" });
                true
            }
            Err(e) => {
                log!("sentence check: the model did not load: {e}");
                false
            }
        }
    }

    fn set_want(&mut self, to: Backend) {
        if to != self.want {
            self.want = to;
            self.since = Instant::now();
        }
    }

    /// Time left before the wanted backend is applied (None: nothing to change).
    fn due_in(&self) -> Option<Duration> {
        change(self.loaded.as_ref().map(|l| l.1), self.want)?;
        Some(settle(self.want).saturating_sub(self.since.elapsed()))
    }

    /// Apply the wanted backend once it has settled. False: the model failed to load.
    fn tick(&mut self, french: bool) -> bool {
        if self.since.elapsed() < settle(self.want) {
            return true;
        }
        match change(self.loaded.as_ref().map(|l| l.1), self.want) {
            None => true,
            Some(None) => {
                self.loaded = None;
                log!("sentence check: GPU model freed (game foreground)");
                true
            }
            Some(Some(gpu)) => self.load(gpu, french, "settled"),
        }
    }

    /// The reviewer for a look now, loading one if none is in memory (on the CPU in a game).
    fn get(&mut self, french: bool) -> Option<&mut Reviewer<Llama>> {
        if self.loaded.is_none() {
            let gpu = self.want == Backend::Gpu;
            if !self.load(gpu, french, if self.want == Backend::Idle { "asked in a game" } else { "asked" }) {
                return None;
            }
        }
        self.loaded.as_mut().map(|l| &mut l.0)
    }
}

fn run(shared: Arc<Shared>, rx: Receiver<Job>, dlls: PathBuf, model: PathBuf, params: Params, mut french: bool, mut gpu_mode: GpuMode, mut in_game: bool) {
    below_normal();
    let vulkan = has_vulkan_dll(&dlls);
    let want = wanted(vulkan, gpu_mode, in_game);
    let mut m = Model { dlls, path: model, vulkan, loaded: None, want, since: Instant::now() };
    if want != Backend::Idle && !m.load(want == Backend::Gpu, french, "start") {
        return;
    }
    let mut st = State { shared, params, personal: None, reverted: HashSet::new(), engine: None, engine_tried: None, epoch: u64::MAX, upto: 0 };
    let mut last: Option<Request> = None;
    let mut flushed = true;
    let mut last_at = Instant::now();
    let mut pending_suggest: Option<(SuggestReq, Instant)> = None;
    loop {
        let flush_left = FLUSH_AFTER.saturating_sub(last_at.elapsed());
        let timeout = match (flushed, &pending_suggest) {
            (_, Some((_, at))) => {
                let p_left = PREDICT_AFTER.saturating_sub(at.elapsed());
                if flushed { p_left } else { p_left.min(flush_left) }
            }
            (false, None) => flush_left,
            (true, None) => Duration::MAX,
        };
        let timeout = m.due_in().map_or(timeout, |d| timeout.min(d));
        let first = if timeout == Duration::MAX {
            match rx.recv() {
                Ok(j) => j,
                Err(_) => return,
            }
        } else {
            match rx.recv_timeout(timeout) {
                Ok(j) => j,
                Err(RecvTimeoutError::Timeout) => {
                    if !m.tick(french) {
                        return;
                    }
                    if let Some((req, _)) = pending_suggest.take_if(|(_, at)| at.elapsed() >= PREDICT_AFTER) {
                        let Some(reviewer) = m.get(french) else { return };
                        run_suggest(&st, reviewer, req);
                    } else if pending_suggest.is_none() && !flushed && last_at.elapsed() >= FLUSH_AFTER {
                        flushed = true;
                        if let Some(r) = &last {
                            let Some(reviewer) = m.get(french) else { return };
                            look(&mut st, reviewer, r, true);
                        }
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        last_at = Instant::now();
        let mut newest = None;
        for job in std::iter::once(first).chain(rx.try_iter()) {
            match job {
                Job::Review(r) => {
                    newest = Some(r);
                    pending_suggest = None;
                }
                Job::Suggest(req) => pending_suggest = Some((req, Instant::now())),
                Job::Personal { learned, words } => st.set_personal(learned, words),
                Job::Params(p) => {
                    if let Some(e) = &mut st.engine {
                        e.set_params(p.clone());
                    }
                    st.params = p;
                }
                Job::French(on) => {
                    french = on;
                    if let Some((r, _)) = &mut m.loaded {
                        r.config_mut().candidates.french = on;
                    }
                }
                Job::GpuMode(m) => gpu_mode = m,
                Job::InGame(g) => in_game = g,
                Job::Reverted(from, to) => {
                    st.reverted.insert((from.to_lowercase(), to.to_lowercase()));
                }
            }
        }
        m.set_want(wanted(m.vulkan, gpu_mode, in_game));
        if !m.tick(french) {
            return;
        }
        if let Some(r) = newest {
            let Some(reviewer) = m.get(french) else { return };
            look(&mut st, reviewer, &r, false);
            last = Some(r);
            flushed = false;
        }
    }
}

fn run_suggest(st: &State, reviewer: &mut Reviewer<Llama>, req: SuggestReq) {
    if !req.prefix.is_empty() || !req.before.ends_with(' ') || req.before.split_whitespace().count() < 2 {
        return;
    }
    let neural = reviewer.predict_next(&req.before, req.p_fr, 2, 3);
    let mut merged = req.fast.clone();
    for (w, p) in neural {
        if p < 0.18 {
            continue;
        }
        if !merged.iter().any(|x| x.eq_ignore_ascii_case(&w)) {
            merged.push(w);
        }
        if merged.len() >= 3 {
            break;
        }
    }
    if !merged.is_empty() && merged != req.fast {
        st.shared.send(Cmd::NeuralSuggest { seq: req.seq, epoch: req.epoch, words: merged });
    }
}

/// One look: the words due in `r` that were not read yet (`flush`: the last ones too, without
/// moving the mark, so they are read again once their right context exists).
fn look(st: &mut State, reviewer: &mut Reviewer<Llama>, r: &Request, flush: bool) {
    if r.epoch != st.epoch {
        st.epoch = r.epoch;
        st.upto = 0;
    } else {
        st.upto = st.upto.min(r.dirty_from);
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
    let epoch = st.epoch;
    let upto = st.upto;
    let shared = st.shared.clone();
    if st.engine().is_none() {
        return;
    }
    let env = Env { field: r.field, layout: r.layout, p_fr_prior: r.p_fr_prior, window_words: None, app: r.app.as_deref() };
    let t = Instant::now();
    let mut fixes = reviewer.review_range(st.engine.as_ref().unwrap(), &text, &env, start..due.end);
    if let Some(err) = &reviewer.last_error {
        log!("sentence check: model error: {err}");
    }
    fixes.retain(|f| !st.reverted.contains(&(f.from.to_lowercase(), f.to.to_lowercase())));
    let ms = t.elapsed().as_secs_f64() * 1e3;
    if !flush {
        st.upto = upto.max(abs(words[due.end - 1].end));
    }
    vlog!("sentence check: {} words, {} looks in {ms:.0} ms{}, {} fixes", due.end - start, reviewer.looks.len(), if flush { " (pause)" } else { "" }, fixes.len());
    let Some((first, old, new)) = rewrite(&text, &fixes) else { return };
    if !flush {
        let delta = new.chars().count() as isize - old.chars().count() as isize;
        st.upto = (st.upto as isize + delta).max(0) as usize;
    }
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

    #[test]
    fn dirty_from_rewinds_upto_for_retyped_words() {
        let t = "one two three four ";
        let w = split(t);
        let abs = |b: usize| t[..b].chars().count();
        // upto was at 14 ("one two three "), then user backspaced to char 4 ("one ")
        let mut upto = 14usize;
        let dirty_from = 4usize;
        upto = upto.min(dirty_from);
        assert_eq!(first_unread(&w, w.len(), upto, 0, abs), 1);
    }

    #[test]
    fn rewrite_handles_empty_to_for_duplicate_word_deletion() {
        let t = "the the dog ran";
        let f = [sentence::Fix { word_index: 1, from: "the".into(), to: String::new(), margin: 1.0, kind: sentence::Kind::Set, start: 3, end: 7 }];
        let (first, old, new) = rewrite(t, &f).unwrap();
        assert_eq!(first, 3);
        assert_eq!(old, " the dog ran");
        assert_eq!(new, " dog ran");
    }

    #[test]
    fn a_game_frees_only_the_gpu_and_an_alt_tab_loads_nothing() {
        use Backend::*;
        assert_eq!(wanted(true, GpuMode::Auto, false), Gpu);
        assert_eq!(wanted(true, GpuMode::Auto, true), Idle);
        assert_eq!(wanted(false, GpuMode::Auto, false), Cpu);
        assert_eq!(wanted(true, GpuMode::On, true), Gpu);
        assert_eq!(wanted(true, GpuMode::Off, true), Cpu);
        // in a game: the GPU model is freed, a CPU one loaded for a look stays, nothing loads
        assert_eq!(change(Some(true), Idle), Some(None));
        assert_eq!(change(Some(false), Idle), None);
        assert_eq!(change(None, Idle), None);
        // out of it: the right backend loads, the right one is kept
        assert_eq!(change(None, Gpu), Some(Some(true)));
        assert_eq!(change(Some(false), Gpu), Some(Some(true)));
        assert_eq!(change(Some(true), Gpu), None);
        assert_eq!(change(Some(true), Cpu), Some(Some(false)));
        // a quick look elsewhere does not free the GPU; a pass through the desktop barely waits
        assert!(settle(Idle) >= Duration::from_secs(10));
        assert!(settle(Gpu) <= Duration::from_secs(3));
    }
}
