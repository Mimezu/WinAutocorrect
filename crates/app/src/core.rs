//! The engine thread (M2 plan "The keystroke path" 2-7): owns the correction `Engine`, the
//! `typing::Machine`, the dead-key composer, the injector and the learning saves. It takes the
//! hook's events and the control commands from one channel, runs the machine, and turns its
//! actions into `SendInput` calls (one per correction, hold spanning the whole call, abort at
//! 40 ms) and engine calls. It also decides when the hook is installed at all (off, paused,
//! a game in front: no hook), checks the hook's health, and sends the liveness probe.
//! Also here: the types the threads share (`Shared`, `Status`, `Snapshot`, `Cmd`).
//! Rule: nothing typed is logged; counts and timings only.
//! Doc: docs/APP.md.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::{Engine, FieldKind, Kind, Reason, RevertOutcome, TypedOutcome, TypingStats};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::apps::{self, Mode, Rule, RuleKind};
use crate::compose::{Composer, DeadKeys};
use crate::settings::Settings;
use crate::stats::{Health, STATS};
use crate::store::{self, Debounce, FileWatch};
use crate::sys::hook::{self, Ev, HookThread, MARK_OURS, MARK_REPLAY};
use crate::sys::{inject, layout, qpc};
use crate::typing::{Action, Boundary, Field, KeyIn, KeyKind, Learn, Machine, RawKey};
use crate::{log, vlog};

/// What the engine thread receives.
pub enum Msg {
    Key(Ev),
    Cmd(Cmd),
}

/// Control commands (tray, hotkey, context thread, a second instance).
pub enum Cmd {
    Toggle,
    SetOn(bool),
    /// Pause for this many milliseconds.
    Pause(u64),
    Resume,
    Incognito(bool),
    /// Add an Off rule for the app in front.
    OffInThisApp,
    /// Revert the n-th recent correction (learning only; the text is not touched).
    Revert(usize),
    /// `Shared::settings` changed: re-read it.
    SettingsChanged,
    /// `Shared::snapshot` changed.
    Snapshot,
    HotkeyStatus(Option<String>),
    LayoutLearned(isize, DeadKeys),
    /// The tray's "Download data…".
    DownloadData,
    /// The download finished: load the engine if it is still missing.
    DataReady,
    /// Download the sentence model alone (the dictionaries are in place).
    DownloadModel,
    /// The sentence model download finished: start the second look.
    ModelReady,
    /// Save and stop; the ack is sent when done.
    Quit(Sender<()>),
    // --- the settings window (step 2) ---
    /// The learned words, answered on the channel (empty when there is no engine).
    LearnedList(Sender<Vec<engine::personal::Learned>>),
    /// Forget one learned word, an import group, or everything learned.
    Forget(Forget),
    /// Add names as `Source::Imported` under a group (the WoW import), after the user confirmed.
    ImportNames { group: String, names: Vec<String> },
    /// Which of these lowercase words the engine already knows (lexicon, user list, learned):
    /// the import list drops them. Answered on the channel, one flag per word.
    KnownWords(Vec<String>, Sender<Vec<bool>>),
    /// `words.txt` was saved by the settings window: reload it now.
    ReloadWords,
    /// Write the learned words as plain text to the path; the count or the error on the channel.
    ExportLearned(std::path::PathBuf, Sender<Result<usize, String>>),
    /// The sentence model wants to change earlier words (`second_look.rs`).
    SentenceFix(crate::second_look::Fix),
    /// The same, again after keys that were already in the field (count of tries).
    SentenceFixRetry(crate::second_look::Fix, u32),
    /// Neural next-word prediction ready for the suggestion bubble.
    NeuralSuggest { seq: u64, epoch: u64, words: Vec<String> },
}

/// What `Cmd::Forget` forgets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Forget {
    Word(String),
    Group(String),
    Everything,
}

/// Requests to the context thread (`Shared::ctx_cmds`, posted with `WM_CTX_CMD`).
pub enum CtxCmd {
    /// Read the text before the caret and say whether it ends with the word (seq = the letter).
    Verify { seq: u64, word: String },
    /// WoW (tier 3, docs/WOW-LINK.md): grab the addon's strip and say whether it shows a chat
    /// box with our last token (`hash12`) and, when we know it, our field length.
    VerifyLink { seq: u64, hash12: u16, len: Option<usize> },
    Refresh,
}

/// The context thread's answer to a verify request.
#[derive(Clone, Copy, Debug)]
pub struct Verify {
    pub seq: u64,
    pub ok: bool,
    /// Tier 3 only: `!ok` because no valid strip was read (else the strip did not fit).
    pub no_link: bool,
}

/// What the context thread knows about the window in front.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub hwnd: isize,
    pub pid: u32,
    pub product: String,
    pub exe: String,
    pub class: String,
    pub app_key: String,
    pub mode: Mode,
    pub kind: RuleKind,
    pub user_rule: Option<usize>,
    /// A game under an Off rule: the hook comes out while it is in front.
    pub unhook: bool,
    pub tier: u8,
    pub tier_why: &'static str,
    pub field: FieldKind,
    pub password: bool,
    pub elevated: bool,
    /// The caret sits at the start of an empty field (Tier 1 only).
    pub before_empty: Option<bool>,
    pub hkl: isize,
}

impl Snapshot {
    /// Keys are decoded and words corrected here.
    pub fn corrects(&self) -> bool {
        self.mode.corrects() && self.tier >= 1 && !self.password && !self.elevated
    }

    /// WoW under "Correct via link" (tier 3): every correction waits for the addon's strip.
    pub fn via_link(&self) -> bool {
        self.mode.via_link() && self.tier == 3
    }

    /// What changes the machine's field.
    fn field_key(&self) -> (isize, u32, u8, FieldKind, String) {
        (self.hwnd, self.pid, self.tier, self.field, self.app_key.clone())
    }
}

/// The app's state as the tray shows it.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub on: bool,
    pub paused_until: Option<Instant>,
    pub incognito: bool,
    /// The app turned itself off, or has no data: the reason.
    pub problem: Option<String>,
    pub hotkey_error: Option<String>,
    /// The app in front (its key) and whether a rule keeps it off there.
    pub app: String,
    pub app_off: bool,
    pub hook_installed: bool,
    /// No engine data was found: the tray offers the download.
    pub data_missing: bool,
    /// The WoW link said Autocorrect Forever is loaded: both would correct the chat.
    pub acf_seen: bool,
}

/// What the tray and the Apps page say when `acf_seen` is set.
pub const ACF_NOTE: &str = "Autocorrect Forever also corrects WoW chat; turn one off to avoid double fixes.";

impl Status {
    pub fn paused(&self) -> bool {
        self.paused_until.is_some_and(|t| Instant::now() < t)
    }

    pub fn look(&self) -> crate::icon::Look {
        use crate::icon::Look;
        if self.problem.is_some() {
            Look::Problem
        } else if !self.on {
            Look::Off
        } else if self.paused() {
            Look::Paused
        } else if self.incognito {
            Look::Incognito
        } else {
            Look::On
        }
    }

    /// One line for the tooltip and the menu head.
    pub fn words(&self) -> String {
        if let Some(p) = &self.problem {
            return format!("Problem: {p}");
        }
        if !self.on {
            return "Off".into();
        }
        if let Some(t) = self.paused_until.filter(|t| Instant::now() < *t) {
            let mins = (t - Instant::now()).as_secs().div_ceil(60);
            return if mins >= 90 { format!("Paused · {} h left", mins.div_ceil(60)) } else { format!("Paused · {mins} min left") };
        }
        let mut s = if self.incognito { "On · incognito".to_string() } else { "On".to_string() };
        if !self.app.is_empty() {
            s.push_str(" · ");
            s.push_str(&self.app);
            if self.app_off {
                s.push_str(" (off here)");
            }
        }
        s
    }
}

/// A recent correction (in memory only, the tray's "Recent corrections").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recent {
    pub typed: String,
    pub corrected: String,
    pub app: String,
}

/// Everything the threads share.
pub struct Shared {
    pub status: Mutex<Status>,
    pub settings: Mutex<Settings>,
    pub defaults: Vec<Rule>,
    pub recent: Mutex<VecDeque<Recent>>,
    pub snapshot: Mutex<Arc<Snapshot>>,
    pub verify: Mutex<Option<Verify>>,
    pub ctx_cmds: Mutex<VecDeque<CtxCmd>>,
    pub ctx_tid: AtomicU32,
    pub tray_hwnd: AtomicIsize,
    pub toast: Mutex<Option<(String, String)>>,
    pub download: Mutex<crate::sys::download::Progress>,
    /// `--settings-only`: the hook is never installed (the window alone, for visual checks).
    pub no_hook: std::sync::atomic::AtomicBool,
    tx: Mutex<Option<Sender<Msg>>>,
    pub started: Instant,
}

impl Shared {
    pub fn new(settings: Settings) -> Shared {
        let status = Status { on: settings.enabled, incognito: settings.incognito, ..Default::default() };
        Shared {
            status: Mutex::new(status),
            settings: Mutex::new(settings),
            defaults: apps::defaults(),
            recent: Mutex::new(VecDeque::new()),
            snapshot: Mutex::new(Arc::new(Snapshot::default())),
            verify: Mutex::new(None),
            ctx_cmds: Mutex::new(VecDeque::new()),
            ctx_tid: AtomicU32::new(0),
            tray_hwnd: AtomicIsize::new(0),
            toast: Mutex::new(None),
            download: Mutex::new(Default::default()),
            no_hook: std::sync::atomic::AtomicBool::new(false),
            tx: Mutex::new(None),
            started: Instant::now(),
        }
    }

    pub fn set_tx(&self, tx: Sender<Msg>) {
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }

    /// A command for the engine thread.
    pub fn send(&self, cmd: Cmd) {
        if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(Msg::Cmd(cmd));
        }
    }

    /// A request for the context thread.
    pub fn ctx_send(&self, cmd: CtxCmd) {
        self.ctx_cmds.lock().unwrap_or_else(|e| e.into_inner()).push_back(cmd);
        let tid = self.ctx_tid.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(tid, crate::sys::context::WM_CTX_CMD, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
            }
        }
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Milliseconds since the app started.
    pub fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Ask the tray to redraw its icon and tooltip.
    pub fn refresh_tray(&self) {
        crate::tray::post(self, crate::tray::WM_TRAY_REFRESH);
    }

    pub fn toast(&self, title: &str, text: &str) {
        *self.toast.lock().unwrap_or_else(|e| e.into_inner()) = Some((title.to_string(), text.to_string()));
        crate::tray::post(self, crate::tray::WM_TRAY_TOAST);
    }
}

/// Unix seconds (for the engine's decay clock).
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Probe the hook this often while events flow.
const PROBE_EVERY: Duration = Duration::from_secs(30);
const PROBE_WAIT: Duration = Duration::from_millis(150);

pub struct Core {
    shared: Arc<Shared>,
    rx: Receiver<Msg>,
    pending: VecDeque<Msg>,
    hook: HookThread,
    engine: Option<Engine>,
    machine: Machine,
    composer: Composer,
    tables: HashMap<isize, Arc<DeadKeys>>,
    learning: HashSet<isize>,
    hkl: isize,
    table: Arc<DeadKeys>,
    snapshot: Arc<Snapshot>,
    field_key: Option<(isize, u32, u8, FieldKind, String)>,
    active: bool,
    t0: i64,
    armed_seq: u64,
    /// The foreground window of the last decoded key (0 = unknown).
    key_fg: isize,
    /// A foreground window we already asked the context thread about (missed focus event).
    asked_fg: isize,
    uia_verify: bool,
    health: Health,
    last_health_s: u64,
    last_probe: Instant,
    /// The system's last-input tick right after the last probe (`GetLastInputInfo`).
    probe_input: u32,
    learned: Debounce,
    ever_dirty: bool,
    words: FileWatch,
    /// The second look's thread (None: off, or no model files).
    second: Option<crate::second_look::Handle>,
    /// `machine.words_ended()` when the second look was last asked.
    second_words: u64,
    /// Word pairs (typed, fixed) the user undid this session: the second look leaves them.
    second_reverted: HashSet<(String, String)>,
    /// The second look is wanted (settings: on, typos on); its French & GPU settings.
    second_on: bool,
    second_french: bool,
    second_gpu: crate::settings::GpuMode,
    second_in_game: bool,
    /// The suggestion bubble (settings), and whether one was offered (to take it down).
    suggest_on: bool,
    suggest_next: bool,
    bubble_up: bool,
    last_suggest_seq: u64,
}

/// Start the engine thread. `engine` is `None` when the data is missing (`problem` says why).
pub fn start(shared: Arc<Shared>, rx: Receiver<Msg>, hook: HookThread, engine: Option<Engine>, hkl: isize, table: DeadKeys) {
    let uia_verify = shared.settings.lock().map(|s| s.uia_verify).unwrap_or(true);
    let table = Arc::new(table);
    let mut tables = HashMap::new();
    tables.insert(hkl, table.clone());
    let mut core = Core {
        shared,
        rx,
        pending: VecDeque::new(),
        hook,
        engine,
        machine: Machine::new(),
        composer: Composer::default(),
        tables,
        learning: HashSet::new(),
        hkl,
        table,
        snapshot: Arc::new(Snapshot::default()),
        field_key: None,
        active: false,
        t0: qpc::now(),
        armed_seq: u64::MAX,
        key_fg: 0,
        asked_fg: 0,
        uia_verify,
        health: Health::new(),
        last_health_s: 0,
        last_probe: Instant::now(),
        probe_input: 0,
        learned: Debounce::new(5_000, 60_000),
        ever_dirty: false,
        words: FileWatch::new(store::words_path(), 5_000),
        second: None,
        second_words: 0,
        second_reverted: HashSet::new(),
        second_on: false,
        second_french: false,
        second_gpu: crate::settings::GpuMode::Auto,
        second_in_game: false,
        suggest_on: false,
        suggest_next: false,
        bubble_up: false,
        last_suggest_seq: 0,
    };
    std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || {
            core.apply_settings();
            core.apply();
            core.run();
        })
        .expect("engine thread");
}

/// Ask the engine thread to save and stop; waits up to 3 s.
pub fn shutdown(shared: &Shared) {
    let (tx, rx) = std::sync::mpsc::channel();
    shared.send(Cmd::Quit(tx));
    let _ = rx.recv_timeout(Duration::from_secs(3));
}

impl Core {
    fn run(&mut self) {
        loop {
            let msg = match self.pending.pop_front() {
                Some(m) => m,
                None => match self.rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(m) => m,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        self.housekeeping();
                        continue;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                },
            };
            match msg {
                Msg::Key(ev) => {
                    STATS.queue_pop();
                    self.key(ev);
                }
                Msg::Cmd(c) => {
                    if self.cmd(c) {
                        return;
                    }
                }
            }
            self.housekeeping();
        }
    }

    // --- settings and state ----------------------------------------------------------------

    fn apply_settings(&mut self) {
        let s = self.shared.settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        self.machine.set_filter(s.filter());
        self.machine.set_incognito(s.incognito);
        self.uia_verify = s.uia_verify;
        hook::HOLD_ABORT_US.store(s.hold_abort_ms.clamp(10, 500) * 1000, Ordering::Relaxed);
        STATS.slow_threshold_us.store(s.auto_off_us.max(100), Ordering::Relaxed);
        crate::log::set_verbose(s.verbose_log || crate::log::verbose());
        if let Some(e) = &mut self.engine {
            let mut p = e.params().clone().with_strength(s.strength);
            p.reverts_to_learn = s.reverts();
            p.accent_cross = s.cross_language_accents;
            if p != *e.params() {
                e.set_params(p.clone());
                if let Some(h) = &self.second {
                    h.send(crate::second_look::Job::Params(p));
                }
            }
        }
        self.suggest_on = s.suggest;
        self.suggest_next = s.suggest_next;
        hook::set_suggest_keys(s.suggest_take, s.suggest_cycle);
        if !self.suggest_on {
            self.hide_bubble();
        }
        self.second_on = s.sentence_check && s.typos;
        if !self.second_on && self.second.take().is_some() {
            log!("sentence check: off (model unloaded)");
        }
        if self.second_on && self.second.is_none() && let Some(e) = &self.engine {
            let in_game = self.snapshot.kind == RuleKind::Game;
            self.second_gpu = s.second_look_gpu;
            self.second_in_game = in_game;
            self.second = crate::second_look::start(self.shared.clone(), e.params().clone(), s.sentence_french, s.second_look_gpu, in_game);
            self.second_french = s.sentence_french;
            self.sync_second();
        }
        if self.second_french != s.sentence_french {
            self.second_french = s.sentence_french;
            if let Some(h) = &self.second {
                h.send(crate::second_look::Job::French(s.sentence_french));
            }
        }
        if self.second_gpu != s.second_look_gpu {
            self.second_gpu = s.second_look_gpu;
            if let Some(h) = &self.second {
                h.send(crate::second_look::Job::GpuMode(s.second_look_gpu));
            }
        }
        {
            let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
            st.incognito = s.incognito;
        }
        crate::sys::hotkey::set(vec![(1, s.hotkey_toggle.clone())]);
        if let Err(e) = crate::sys::autostart::sync(s.start_with_windows) {
            log!("autostart: {e}");
        }
    }

    /// Install or uninstall the hook and decide whether keys feed the machine.
    fn apply(&mut self) {
        let in_game = self.snapshot.kind == RuleKind::Game;
        if in_game != self.second_in_game {
            self.second_in_game = in_game;
            if let Some(h) = &self.second {
                h.send(crate::second_look::Job::InGame(in_game));
            }
        }
        let (on, paused, problem) = {
            let st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
            (st.on, st.paused(), st.problem.is_some())
        };
        let want_hook = on && !paused && !problem && !self.snapshot.unhook && self.engine.is_some() && !self.shared.no_hook.load(Ordering::Relaxed);
        if want_hook != self.hook.installed() {
            let ok = if want_hook { self.hook.install() } else { self.hook.uninstall() };
            log!("hook {} ({})", if want_hook { "installed" } else { "removed" }, if ok { "ok" } else { "FAILED" });
            if want_hook && !ok {
                let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
                st.problem = Some("the keyboard hook could not be installed".into());
            }
        }
        let active = want_hook && self.hook.installed() && self.snapshot.corrects();
        if active != self.active {
            self.active = active;
            self.hide_bubble();
            hook::disarm();
            hook::arm_undo(false);
            self.armed_seq = u64::MAX;
            if !active {
                let mut out = vec![];
                self.machine.focus(Field::default(), None, &mut out);
                self.composer.reset();
                self.learn_all(out);
            }
        }
        let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
        st.hook_installed = self.hook.installed();
        st.app = self.snapshot.app_key.clone();
        st.app_off = !self.snapshot.mode.corrects() || self.snapshot.elevated;
    }

    fn cmd(&mut self, c: Cmd) -> bool {
        match c {
            Cmd::SentenceFix(f) => self.second_fix(f, 0),
            Cmd::SentenceFixRetry(f, tries) => self.second_fix(f, tries),
            Cmd::NeuralSuggest { seq, epoch, words } => {
                let snap = &self.snapshot;
                let place_ok = !snap.via_link() && snap.kind != crate::apps::RuleKind::Game && !snap.password && matches!(self.machine.field().kind, FieldKind::Text | FieldKind::Chat);
                if seq == self.last_suggest_seq && epoch == self.machine.snap().epoch && self.active && self.suggest_on && place_ok && !words.is_empty() {
                    crate::sys::bubble::offer(seq, words);
                    self.bubble_up = true;
                }
            }
            Cmd::Toggle => {
                let on = {
                    let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    st.on = !st.on;
                    st.paused_until = None;
                    if st.on {
                        st.problem = None;
                    }
                    st.on
                };
                self.set_enabled(on);
            }
            Cmd::SetOn(on) => {
                {
                    let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    st.on = on;
                    st.paused_until = None;
                    if on {
                        st.problem = None;
                    }
                }
                self.set_enabled(on);
            }
            Cmd::Pause(ms) => {
                {
                    let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    st.paused_until = Some(Instant::now() + Duration::from_millis(ms));
                }
                log!("paused for {} s", ms / 1000);
                self.apply();
                self.shared.refresh_tray();
            }
            Cmd::Resume => {
                {
                    let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    st.paused_until = None;
                }
                self.apply();
                self.shared.refresh_tray();
            }
            Cmd::Incognito(on) => {
                {
                    let mut s = self.shared.settings.lock().unwrap_or_else(|e| e.into_inner());
                    s.incognito = on;
                    s.save();
                }
                self.apply_settings();
                log!("incognito {}", if on { "on" } else { "off" });
                self.shared.refresh_tray();
            }
            Cmd::OffInThisApp => {
                let snap = self.snapshot.clone();
                if !snap.app_key.is_empty() {
                    let rule = if !snap.product.is_empty() { Rule::product(&snap.product, Mode::Off, RuleKind::User) } else { Rule::exe(&snap.exe, Mode::Off, RuleKind::User) };
                    {
                        let mut s = self.shared.settings.lock().unwrap_or_else(|e| e.into_inner());
                        if !s.rules.contains(&rule) {
                            s.rules.insert(0, rule);
                            s.save();
                        }
                    }
                    log!("rule added: off in {}", snap.app_key);
                    self.shared.ctx_send(CtxCmd::Refresh);
                }
            }
            Cmd::Revert(i) => {
                let r = self.shared.recent.lock().unwrap_or_else(|e| e.into_inner()).remove(i);
                if let Some(r) = r {
                    self.learn(Learn::Revert { typed: r.typed, corrected: r.corrected });
                }
            }
            Cmd::SettingsChanged => {
                self.apply_settings();
                self.apply();
                self.shared.ctx_send(CtxCmd::Refresh);
                self.shared.refresh_tray();
            }
            Cmd::Snapshot => self.on_snapshot(),
            Cmd::HotkeyStatus(err) => {
                match &err {
                    Some(e) => log!("hotkey: {e}"),
                    None => vlog!("hotkey registered"),
                }
                self.shared.status.lock().unwrap_or_else(|e| e.into_inner()).hotkey_error = err;
                self.shared.refresh_tray();
            }
            Cmd::LayoutLearned(hkl, table) => {
                log!("layout {} learned: {} dead keys, {} compositions", layout::hkl_name(hkl), table.dead.len(), table.compose.len());
                let table = Arc::new(table);
                self.tables.insert(hkl, table.clone());
                self.learning.remove(&hkl);
                if hkl == self.hkl {
                    self.table = table;
                    self.machine.set_layout(layout::engine_layout(hkl, &self.table));
                }
            }
            Cmd::DownloadData => {
                let model = crate::sys::download::model_wanted(&self.shared.settings.lock().unwrap_or_else(|e| e.into_inner()));
                crate::sys::download::start(self.shared.clone(), true, model);
            }
            Cmd::DownloadModel => crate::sys::download::start(self.shared.clone(), false, true),
            Cmd::ModelReady => {
                if self.second.is_none() {
                    self.apply_settings();
                    if self.second.is_some() {
                        self.shared.toast("Sentence check ready", "The sentence model is in place: it now re-reads words with what follows them.");
                    }
                }
            }
            Cmd::DataReady => {
                if self.engine.is_none() {
                    let settings = self.shared.settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    match crate::app::load_engine(&settings) {
                        Ok(e) => {
                            self.engine = Some(e);
                            {
                                let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
                                st.data_missing = false;
                                st.problem = None;
                            }
                            self.apply_settings();
                            self.apply();
                            self.shared.toast("WinAutocorrect is ready", "The engine data is in place.");
                        }
                        Err(why) => {
                            log!("{why}");
                            self.shared.status.lock().unwrap_or_else(|e| e.into_inner()).problem = Some(why);
                        }
                    }
                    self.shared.refresh_tray();
                }
            }
            Cmd::Quit(ack) => {
                if self.ever_dirty {
                    self.save_learned(true);
                }
                if self.hook.installed() {
                    self.hook.uninstall();
                }
                log!("stats: {}", STATS.summary());
                let _ = ack.send(());
                return true;
            }
            Cmd::LearnedList(reply) => {
                let list = self.engine.as_ref().map(|e| e.personal().learned().cloned().collect()).unwrap_or_default();
                let _ = reply.send(list);
            }
            Cmd::Forget(what) => {
                if let Some(e) = &mut self.engine {
                    match what {
                        Forget::Word(w) => {
                            if e.personal_mut().remove_learned(&w) {
                                log!("forgot a learned word");
                            }
                        }
                        Forget::Group(g) => {
                            let n = e.personal_mut().remove_group(&g);
                            log!("forgot the group {g}: {n} words");
                        }
                        Forget::Everything => {
                            e.reset_personal();
                            e.phrases_mut().clear(None);
                            let text = store::load_words(&store::words_path());
                            e.personal_mut().load_user_list(&text);
                            e.on_session_start();
                            log!("forgot everything learned");
                        }
                    }
                    self.save_learned(true);
                }
            }
            Cmd::ImportNames { group, names } => {
                if let Some(e) = &mut self.engine {
                    let now = unix_now();
                    let n = names.len();
                    for w in names {
                        e.personal_mut().add_learned(&w, engine::Source::Imported, false, Some(&group), now);
                    }
                    log!("imported {n} names as the group {group}");
                    self.save_learned(true);
                }
            }
            Cmd::KnownWords(words, reply) => {
                let known = match &self.engine {
                    Some(e) => words.iter().map(|w| e.data().lexicon.lookup_str(w).is_some() || e.personal().is_user_or_learned_word(w)).collect(),
                    None => vec![false; words.len()],
                };
                let _ = reply.send(known);
            }
            Cmd::ReloadWords => {
                self.words.written();
                self.reload_words();
            }
            Cmd::ExportLearned(path, reply) => {
                let r = match &self.engine {
                    Some(e) => {
                        let mut ws: Vec<&engine::personal::Learned> = e.personal().learned().collect();
                        ws.sort_by(|a, b| a.word.cmp(&b.word));
                        let mut text = String::from("# WinAutocorrect learned words: word, source, times, group\n");
                        for w in &ws {
                            text.push_str(&format!("{}\t{:?}\t{}\t{}\n", w.word, w.source, w.count, w.group.as_deref().unwrap_or("")));
                        }
                        crate::settings::atomic_write(&path, text.as_bytes()).map(|_| ws.len()).map_err(|e| format!("{}: {e}", path.display()))
                    }
                    None => Err("no engine data loaded".into()),
                };
                let _ = reply.send(r);
            }
        }
        false
    }

    fn set_enabled(&mut self, on: bool) {
        let hotkey = {
            let mut s = self.shared.settings.lock().unwrap_or_else(|e| e.into_inner());
            if s.enabled != on {
                s.enabled = on;
                s.save();
            }
            s.hotkey_toggle.clone()
        };
        log!("{}", if on { "on" } else { "off" });
        // the small card in the corner, every time it switches (shortcut, tray click, menu)
        let sub = match (hotkey.trim().is_empty(), on) {
            (true, _) => String::new(),
            (false, true) => format!("{hotkey} turns it off"),
            (false, false) => format!("{hotkey} turns it back on"),
        };
        crate::sys::notice::show(if on { "Autocorrect on" } else { "Autocorrect off" }, &sub, on);
        self.apply();
        self.shared.refresh_tray();
    }

    fn on_snapshot(&mut self) {
        let snap = self.shared.snapshot();
        self.asked_fg = 0;
        let changed = self.field_key.as_ref() != Some(&snap.field_key());
        self.snapshot = snap;
        if self.snapshot.hkl != 0 && self.snapshot.hkl != self.hkl {
            self.switch_layout(self.snapshot.hkl);
        }
        self.apply();
        if changed {
            self.field_key = Some(self.snapshot.field_key());
            let field = Field { kind: self.snapshot.field, app: Some(self.snapshot.app_key.clone()).filter(|a| !a.is_empty()), layout: layout::engine_layout(self.hkl, &self.table), p_fr_prior: None };
            let mut out = vec![];
            self.machine.focus(field, self.snapshot.before_empty, &mut out);
            self.composer.reset();
            self.hide_bubble();
            hook::disarm();
            hook::arm_undo(false);
            self.learn_all(out);
        }
        self.shared.refresh_tray();
    }

    fn switch_layout(&mut self, hkl: isize) {
        self.hkl = hkl;
        match self.tables.get(&hkl) {
            Some(t) => self.table = t.clone(),
            None => {
                // (until the worker has learned it: the US-International letters for an English
                // layout, nothing for the others; the composer still takes kernel-composed letters)
                self.table = Arc::new(if hkl as u64 & 0xFFFF == 0x0409 { DeadKeys::us_international() } else { DeadKeys::default() });
                if self.learning.insert(hkl) {
                    let shared = self.shared.clone();
                    std::thread::Builder::new()
                        .name("layout".into())
                        .spawn(move || {
                            let t = layout::learn(hkl);
                            shared.send(Cmd::LayoutLearned(hkl, t));
                        })
                        .ok();
                }
            }
        }
        self.machine.set_layout(layout::engine_layout(hkl, &self.table));
        self.composer.reset();
        vlog!("layout now {}", layout::hkl_name(hkl));
    }

    // --- the keystroke path ------------------------------------------------------------------

    fn key(&mut self, ev: Ev) {
        match ev.kind {
            hook::Kind::Probe => {
                STATS.probes_seen.fetch_add(1, Ordering::Relaxed);
                return;
            }
            hook::Kind::Accept => {
                self.take_suggestion(ev);
                return;
            }
            hook::Kind::Cycle => {
                crate::sys::bubble::redraw();
                return;
            }
            hook::Kind::Dismiss => {
                self.hide_bubble();
                return;
            }
            hook::Kind::Held => {
                // (a held key reaching us outside a correction: the hold was released or
                // aborted; replay it now so nothing is lost)
                inject::send(&[inject::replay_event(ev.vk, ev.scan, ev.flags & 1 != 0, ev.up, MARK_REPLAY)]);
                return;
            }
            _ => {}
        }
        if !self.active {
            return;
        }
        if ev.hkl != 0 && ev.hkl != self.hkl {
            self.switch_layout(ev.hkl);
            self.feed(KeyIn::new(ev.seq, self.t_ms(ev.t), KeyKind::Reset));
        }
        if ev.fg != 0 {
            self.key_fg = ev.fg;
            if ev.fg != self.snapshot.hwnd && ev.fg != self.asked_fg {
                // (the window in front is not the one the context describes: a focus event was
                // missed or is late. Ask again; nothing is armed until the answer matches.)
                self.asked_fg = ev.fg;
                vlog!("context is for another window: refresh asked");
                self.shared.ctx_send(CtxCmd::Refresh);
                self.feed(KeyIn::new(ev.seq, self.t_ms(ev.t), KeyKind::Reset));
            }
        }
        let t_ms = self.t_ms(ev.t);
        let raw = RawKey { vk: ev.vk, scan: ev.scan, extended: ev.flags & 1 != 0 };
        let vk = VIRTUAL_KEY(ev.vk as u16);
        let (kind, swallowed) = match ev.kind {
            hook::Kind::Mouse => (KeyKind::Mouse, false),
            hook::Kind::Shortcut => (KeyKind::Shortcut, false),
            hook::Kind::Boundary => {
                let text = self.composer.feed(&self.table, ev.ret, &ev.chars, vk == VK_SPACE);
                (if vk == VK_RETURN { KeyKind::Enter } else { KeyKind::Text(text) }, true)
            }
            hook::Kind::Undo => (KeyKind::Backspace, true),
            hook::Kind::Real => match vk {
                VK_BACK => (KeyKind::Backspace, false),
                VK_RETURN => (KeyKind::Enter, false),
                VK_TAB | VK_ESCAPE | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_DELETE | VK_INSERT => (KeyKind::Nav, false),
                VK_PROCESSKEY => (KeyKind::Reset, false),
                _ => {
                    if ev.ret == i32::MIN {
                        return;
                    }
                    (KeyKind::Text(self.composer.feed(&self.table, ev.ret, &ev.chars, vk == VK_SPACE)), false)
                }
            },
            hook::Kind::Held | hook::Kind::Probe | hook::Kind::Accept | hook::Kind::Cycle | hook::Kind::Dismiss => return,
        };
        if self.composer.take_desynced() {
            // (the kernel's dead-key state and ours disagree: whatever this key is, no
            // correction until the next word)
            vlog!("composer out of step: word model reset");
            self.feed(KeyIn::new(ev.seq, t_ms, KeyKind::Reset));
            if swallowed {
                // (a swallowed boundary still has to reach the app)
                let mut inputs = Vec::with_capacity(2);
                self.boundary_inputs(&Boundary::Key(raw), &mut inputs);
                inject::send(&inputs);
                self.release_hold();
                hook::arm_undo(false);
            }
            return;
        }
        let k = KeyIn { seq: ev.seq, t_ms, kind, swallowed, caps_lock: ev.caps, shift: ev.shift, raw };
        self.feed(k);
        self.suggest(ev.seq);
    }

    // --- the suggestion bubble (sys/bubble.rs) -------------------------------------------------

    fn hide_bubble(&mut self) {
        if self.bubble_up {
            crate::sys::bubble::hide();
            self.bubble_up = false;
        }
    }

    /// After key `seq`: offer what is likely enough for the caret, or take the bubble down.
    fn suggest(&mut self, seq: u64) {
        // (whatever happens below, an answer from the sentence model for an older key is late)
        self.last_suggest_seq = seq;
        let snap = &self.snapshot;
        let field_ok = matches!(self.machine.field().kind, FieldKind::Text | FieldKind::Chat);
        let place_ok = self.suggest_on && self.active && !snap.via_link() && snap.kind != crate::apps::RuleKind::Game && !snap.password && field_ok;
        let Some(engine) = self.engine.as_ref().filter(|_| place_ok) else {
            self.hide_bubble();
            return;
        };
        let (before, prefix) = self.machine.suggest_context();
        if prefix.is_empty() && (!self.suggest_next || !before.ends_with(' ')) {
            self.hide_bubble();
            return;
        }
        let f = self.machine.field();
        let t0 = Instant::now();
        let s = engine.suggest(&before, &prefix, f.app.as_deref(), f.p_fr_prior, f.layout, 3);
        let dt = t0.elapsed().as_micros();
        if dt > 5_000 {
            vlog!("suggestions took {dt} µs");
        }
        let want_neural = self.suggest_next && prefix.is_empty() && before.ends_with(' ') && self.second.is_some();
        let p_fr = if want_neural { engine.p_french(&before, f.p_fr_prior, f.layout) } else { 0.0 };
        let fast: Vec<String> = s.into_iter().map(|x| x.word).collect();
        if fast.is_empty() {
            self.hide_bubble();
        } else {
            crate::sys::bubble::offer(seq, fast.clone());
            self.bubble_up = true;
        }
        if want_neural && let Some(h) = &self.second {
            h.send(crate::second_look::Job::Suggest(crate::second_look::SuggestReq {
                seq,
                epoch: self.machine.snap().epoch,
                abs0: self.machine.base(),
                before,
                prefix,
                p_fr,
                fast,
            }));
        }
    }

    /// The take key (Tab) while the bubble showed: type the highlighted word (the hook holds keys meanwhile),
    /// or send the Tab on when it no longer fits.
    fn take_suggestion(&mut self, ev: Ev) {
        let pick = hook::SUGGEST_PICK.load(Ordering::Acquire) as usize;
        let shown = crate::sys::bubble::shown().filter(|(seq, _)| *seq != u64::MAX);
        self.hide_bubble();
        crate::sys::bubble::hide();
        let mut out = vec![];
        let word = shown.and_then(|(_, w)| w.into_iter().nth(pick));
        let french = match &self.engine {
            Some(e) => {
                let (before, _) = self.machine.suggest_context();
                let f = self.machine.field();
                e.p_french(&before, f.p_fr_prior, f.layout) > 0.5
            }
            None => false,
        };
        let taken = if self.active && !hook::HOLD_ABORTED.load(Ordering::Acquire) {
            word.and_then(|w| self.machine.accept_suggestion(&w, french, &mut out))
        } else {
            if hook::HOLD_ABORTED.load(Ordering::Acquire) {
                STATS.holds_aborted.fetch_add(1, Ordering::Relaxed);
            }
            None
        };
        match taken {
            Some((backspaces, insert)) => {
                let mut inputs = Vec::with_capacity(backspaces * 2 + insert.len() * 2 + 12);
                let held_mods = inject::release_held_mods(self.hkl, &mut inputs);
                inject::backspaces(backspaces, self.hkl, &mut inputs);
                inject::unicode_text(&insert, MARK_OURS, &mut inputs);
                inject::restore_held_mods(&held_mods, self.hkl, &mut inputs);
                inject::send(&inputs);
                hook::arm_undo(false);
                hook::arm_after_take(ev.seq);
                let held = self.release_hold();
                STATS.suggestions_taken.fetch_add(1, Ordering::Relaxed);
                vlog!("suggestion taken: {} letters typed, {held} keys held", insert.chars().count());
                if self.machine.words_ended() != self.second_words {
                    self.second_words = self.machine.words_ended();
                    self.ask_second();
                }
            }
            None => {
                let ext = ev.flags & 1 != 0;
                inject::send(&[inject::replay_event(ev.vk, ev.scan, ext, false, MARK_OURS), inject::replay_event(ev.vk, ev.scan, ext, true, MARK_OURS)]);
                self.release_hold();
                hook::arm_undo(false);
                let t_ms = self.t_ms(ev.t);
                let mut k = KeyIn::new(ev.seq, t_ms, KeyKind::Nav);
                k.raw = RawKey { vk: ev.vk, scan: ev.scan, extended: ext };
                self.feed(k);
            }
        }
        self.learn_all(out);
    }

    fn t_ms(&self, t: i64) -> u64 {
        qpc::ticks_to_ms(t - self.t0)
    }

    fn feed(&mut self, k: KeyIn) {
        let Some(engine) = &self.engine else { return };
        let mut out = Vec::with_capacity(2);
        self.machine.key(k, engine, &mut out);
        self.act(out);
        if self.machine.words_ended() != self.second_words {
            self.second_words = self.machine.words_ended();
            self.ask_second();
        }
    }

    // --- the second look (second_look.rs) ------------------------------------------------------

    /// Post the text before the caret to the sentence model.
    fn ask_second(&mut self) {
        let Some(h) = &self.second else { return };
        if !self.active || self.snapshot.via_link() || !matches!(self.machine.field().kind, FieldKind::Text | FieldKind::Chat) {
            return;
        }
        let snap = self.machine.take_snap();
        let f = self.machine.field();
        h.send(crate::second_look::Job::Review(crate::second_look::Request { epoch: snap.epoch, abs0: snap.abs0, text: snap.text, unknown: snap.unknown, dirty_from: snap.dirty_from, field: f.kind, layout: f.layout, p_fr_prior: f.p_fr_prior, app: f.app.clone() }));
    }

    /// Mirror the user's words to the sentence model's engine.
    fn sync_second(&self) {
        let (Some(h), Some(e)) = (&self.second, &self.engine) else { return };
        h.send(crate::second_look::Job::Personal { learned: e.personal().learned_text(), words: store::load_words(&store::words_path()) });
    }

    /// Type a sentence fix, if the text it read is still there. Keys typed meanwhile are held
    /// and replayed after it; keys that reached the app before the hold are fed to the machine
    /// first (the fix is retried after them).
    fn second_fix(&mut self, f: crate::second_look::Fix, tries: u32) {
        let Some(engine) = &self.engine else { return };
        if !self.active || self.snapshot.via_link() || !(self.second_on || f.read_ahead) {
            return;
        }
        if self.key_fg != 0 && self.key_fg != self.snapshot.hwnd {
            return;
        }
        let blocked = f.pairs.iter().any(|(from, to)| {
            let lower = from.to_lowercase();
            self.second_reverted.contains(&(lower.clone(), to.to_lowercase())) || engine.personal().is_user_or_learned_word(&lower)
        });
        if blocked {
            vlog!("sentence fix left: the user keeps this word");
            return;
        }
        hook::begin_hold();
        let mut got: Vec<Msg> = vec![];
        while let Ok(m) = self.rx.try_recv() {
            got.push(m);
        }
        let state_cmd = |m: &Msg| {
            matches!(
                m,
                Msg::Cmd(
                    Cmd::Snapshot
                        | Cmd::Pause(_)
                        | Cmd::SetOn(_)
                        | Cmd::Toggle
                        | Cmd::Quit(_)
                        | Cmd::Incognito(_)
                        | Cmd::OffInThisApp
                )
            )
        };
        let real = |m: &Msg| matches!(m, Msg::Key(e) if !matches!(e.kind, hook::Kind::Held | hook::Kind::Probe));
        let has_state_cmd = self.pending.iter().any(state_cmd) || got.iter().any(state_cmd);
        let late = self.pending.iter().any(real) || got.iter().any(real);
        let (held, rest): (Vec<Msg>, Vec<Msg>) = got.into_iter().partition(|m| matches!(m, Msg::Key(e) if e.kind == hook::Kind::Held));
        let replay_held = |held: Vec<Msg>| {
            let inputs: Vec<_> = held
                .iter()
                .filter_map(|m| match m {
                    Msg::Key(e) => {
                        STATS.queue_pop();
                        Some(inject::replay_event(e.vk, e.scan, e.flags & 1 != 0, e.up, MARK_REPLAY))
                    }
                    _ => None,
                })
                .collect();
            if !inputs.is_empty() {
                inject::send(&inputs);
            }
        };
        if has_state_cmd {
            replay_held(held);
            self.pending.extend(rest);
            self.release_hold();
            vlog!("sentence fix dropped: window or mode changed");
            return;
        }
        if late {
            // (keys the machine has not seen yet are already in the field: after them, again)
            replay_held(held);
            self.pending.extend(rest);
            self.release_hold();
            if tries < 20 && f.t.elapsed() < Duration::from_secs(3) {
                self.pending.push_back(Msg::Cmd(Cmd::SentenceFixRetry(f, tries + 1)));
            }
            return;
        }
        if hook::HOLD_ABORTED.load(Ordering::Acquire) {
            STATS.holds_aborted.fetch_add(1, Ordering::Relaxed);
            replay_held(held);
            self.pending.extend(rest);
            self.release_hold();
            vlog!("sentence fix dropped: hold aborted");
            return;
        }
        let mut out = vec![];
        let t_ms = self.shared.now_ms();
        let edit = self.machine.sentence_fix(f.epoch, f.at, &f.old, &f.new, f.pairs.clone(), t_ms, &mut out);
        let Some(edit) = edit else {
            replay_held(held);
            self.pending.extend(rest);
            self.release_hold();
            vlog!("sentence fix dropped: the text moved on");
            return;
        };
        let mut inputs = Vec::with_capacity(edit.backspaces * 2 + edit.insert.len() * 2 + 12);
        let held_mods = inject::release_held_mods(self.hkl, &mut inputs);
        inject::backspaces(edit.backspaces, self.hkl, &mut inputs);
        inject::text_with_newlines(&edit.insert, self.hkl, MARK_OURS, &mut inputs);
        inject::restore_held_mods(&held_mods, self.hkl, &mut inputs);
        let t0 = qpc::now();
        let sent = inject::send(&inputs);
        if sent as usize != inputs.len() {
            log!("sentence fix: SendInput sent {sent}/{} events", inputs.len());
        }
        let dt = qpc::ticks_to_us(qpc::now() - t0) as u32;
        let had_held = !held.is_empty();
        replay_held(held);
        self.pending.extend(rest);
        hook::arm_undo(edit.undo && !had_held);
        let held_more = self.release_hold();
        if held_more > 0 {
            hook::arm_undo(false);
        }
        STATS.corrections.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut r) = self.shared.recent.lock() {
            for (typed, corrected) in &f.pairs {
                r.push_front(Recent { typed: typed.clone(), corrected: corrected.clone(), app: self.snapshot.app_key.clone() });
            }
            r.truncate(10);
        }
        vlog!("sentence fix: {}, {} ms after the look, {} keys in {dt} µs", f.kinds, f.t.elapsed().as_millis(), inputs.len());
        self.learn_all(out);
    }

    fn act(&mut self, out: Vec<Action>) {
        // (an undo that could not happen: what it would have taught is void)
        let mut undo_dropped = false;
        for a in out {
            match a {
                Action::Arm(_) if self.key_fg != 0 && self.key_fg != self.snapshot.hwnd => {
                    // (never correct a window the context does not describe)
                    vlog!("not armed: the context is for another window");
                }
                Action::Arm(seq) => {
                    self.armed_seq = seq;
                    hook::arm(seq);
                    if self.snapshot.via_link() {
                        // (WoW: the strip must show our last token; the hash leaves here, never the text)
                        *self.shared.verify.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        let hash12 = crate::wowlink::token_hash12(&self.machine.text());
                        self.shared.ctx_send(CtxCmd::VerifyLink { seq, hash12, len: self.machine.field_len() });
                    } else if self.uia_verify && self.snapshot.tier == 1 {
                        *self.shared.verify.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        self.shared.ctx_send(CtxCmd::Verify { seq, word: self.machine.word() });
                    }
                }
                Action::Disarm => hook::disarm(),
                Action::Correct { backspaces, insert, boundary, typed, corrected, kind, reason } => self.correct(backspaces, insert, boundary, typed, corrected, kind, reason),
                Action::PassBoundary(b) => {
                    let mut inputs = Vec::with_capacity(2);
                    self.boundary_inputs(&b, &mut inputs);
                    inject::send(&inputs);
                    self.release_hold();
                    hook::arm_undo(false);
                }
                Action::Undo { backspaces, insert, pairs_count, .. } => {
                    if hook::HOLD_ABORTED.load(Ordering::Acquire) {
                        // (keys typed after the Backspace already reached the app: undoing now
                        // would cut the wrong letters. The Backspace itself still goes, as the
                        // user's key, and the model starts over from the field as it is.)
                        STATS.holds_aborted.fetch_add(1, Ordering::Relaxed);
                        inject::send(&[inject::vk_event(VK_BACK.0, self.hkl, false, MARK_OURS), inject::vk_event(VK_BACK.0, self.hkl, true, MARK_OURS)]);
                        self.release_hold();
                        hook::arm_undo(false);
                        undo_dropped = true;
                        self.resync_field();
                        vlog!("undo dropped: hold aborted, Backspace passed on");
                        continue;
                    }
                    let mut inputs = Vec::with_capacity(backspaces * 2 + insert.len() * 2 + 12);
                    let held_mods = inject::release_held_mods(self.hkl, &mut inputs);
                    inject::backspaces(backspaces, self.hkl, &mut inputs);
                    inject::text_with_newlines(&insert, self.hkl, MARK_OURS, &mut inputs);
                    inject::restore_held_mods(&held_mods, self.hkl, &mut inputs);
                    let t0 = qpc::now();
                    inject::send(&inputs);
                    let dt = qpc::ticks_to_us(qpc::now() - t0) as u32;
                    let held = self.release_hold();
                    hook::arm_undo(false);
                    STATS.undos.fetch_add(1, Ordering::Relaxed);
                    if let Ok(mut r) = self.shared.recent.lock() {
                        for _ in 0..pairs_count.max(1) {
                            r.pop_front();
                        }
                    }
                    vlog!("undo: {} events in {dt} µs, {held} keys held", inputs.len());
                }
                Action::PassBackspace(_) => {
                    inject::send(&[inject::vk_event(VK_BACK.0, self.hkl, false, MARK_OURS), inject::vk_event(VK_BACK.0, self.hkl, true, MARK_OURS)]);
                    self.release_hold();
                    hook::arm_undo(false);
                }
                Action::Retype { backspaces, insert } => {
                    // (1 backspace: the punctuation key was swallowed and a hold started; 2: it
                    // already reached the app, no hold of ours)
                    let swallowed = backspaces == 1;
                    if swallowed && hook::HOLD_ABORTED.load(Ordering::Acquire) {
                        // (keys after it already reached the app: the punctuation goes where
                        // the caret is now, as typed, and the model starts over)
                        STATS.holds_aborted.fetch_add(1, Ordering::Relaxed);
                        let mut inputs = Vec::with_capacity(insert.len() * 2);
                        inject::unicode_text(&insert, MARK_OURS, &mut inputs);
                        inject::send(&inputs);
                        self.release_hold();
                        hook::arm_undo(false);
                        self.resync_field();
                        vlog!("punctuation move dropped: hold aborted, key passed on");
                        continue;
                    }
                    let mut inputs = Vec::with_capacity(backspaces * 2 + insert.len() * 2 + 12);
                    let held_mods = inject::release_held_mods(self.hkl, &mut inputs);
                    inject::backspaces(backspaces, self.hkl, &mut inputs);
                    inject::unicode_text(&insert, MARK_OURS, &mut inputs);
                    inject::restore_held_mods(&held_mods, self.hkl, &mut inputs);
                    inject::send(&inputs);
                    self.release_hold();
                    hook::arm_undo(false);
                }
                Action::ReadAhead { epoch, at, old, new } => {
                    // (after the key that ended the next word has been handled, like a fix of
                    // the second look: the text there must still be the word as typed)
                    let pairs = vec![(old.clone(), new.clone())];
                    let f = crate::second_look::Fix { epoch, at, old, new, pairs, kinds: "read-ahead".into(), t: Instant::now(), read_ahead: true };
                    self.pending.push_back(Msg::Cmd(Cmd::SentenceFix(f)));
                }
                Action::Learn(Learn::Reject { .. }) if undo_dropped => {}
                Action::Learn(l) => self.learn(l),
            }
        }
    }

    /// The field no longer matches the model (an edit we could not make): forget the text
    /// before the caret, as after a click.
    fn resync_field(&mut self) {
        let Some(engine) = &self.engine else { return };
        let t_ms = self.t_ms(qpc::now());
        let mut out = Vec::with_capacity(2);
        self.machine.key(KeyIn::new(0, t_ms, KeyKind::Reset), engine, &mut out);
        // (only learning comes out of a reset)
        self.learn_all(out);
    }

    fn boundary_inputs(&self, b: &Boundary, out: &mut Vec<INPUT>) {
        match b {
            Boundary::Key(raw) => {
                out.push(inject::replay_event(raw.vk, raw.scan, raw.extended, false, MARK_OURS));
                out.push(inject::replay_event(raw.vk, raw.scan, raw.extended, true, MARK_OURS));
            }
            Boundary::Text(c) => inject::unicode_text(&c.to_string(), MARK_OURS, out),
        }
    }

    fn correct(&mut self, backspaces: usize, insert: String, boundary: Boundary, typed: String, corrected: String, kind: Kind, reason: Reason) {
        let undoable = !matches!(boundary, Boundary::Key(r) if r.vk == VK_RETURN.0 as u32);
        let mut skip: Option<&str> = None;
        if hook::HOLD_ABORTED.load(Ordering::Acquire) {
            STATS.holds_aborted.fetch_add(1, Ordering::Relaxed);
            skip = Some("the hold was aborted");
        } else if self.snapshot.via_link() {
            // (strict, unlike tier 1: no answer in time counts as no link)
            let v = self.shared.verify.lock().unwrap_or_else(|e| e.into_inner()).take();
            match v {
                Some(v) if v.seq == self.armed_seq && v.ok => {
                    STATS.link_ok.fetch_add(1, Ordering::Relaxed);
                }
                Some(v) if v.seq == self.armed_seq && !v.no_link => {
                    STATS.link_mismatch.fetch_add(1, Ordering::Relaxed);
                    skip = Some("the WoW link does not show this word in a chat box");
                }
                _ => {
                    STATS.link_none.fetch_add(1, Ordering::Relaxed);
                    skip = Some("no WoW link");
                }
            }
        } else if self.uia_verify && self.snapshot.tier == 1 {
            let v = self.shared.verify.lock().unwrap_or_else(|e| e.into_inner()).take();
            match v {
                Some(v) if v.seq == self.armed_seq => {
                    if !v.ok {
                        STATS.verify_mismatch.fetch_add(1, Ordering::Relaxed);
                        skip = Some("the field does not end with the word");
                    }
                }
                _ => {
                    STATS.verify_late.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        if let Some(why) = skip {
            vlog!("correction skipped: {why}");
            let mut inputs = Vec::with_capacity(2);
            self.boundary_inputs(&boundary, &mut inputs);
            inject::send(&inputs);
            self.release_hold();
            hook::arm_undo(false);
            self.machine.correction_skipped(&typed, &corrected);
            return;
        }
        let mut inputs = Vec::with_capacity(backspaces * 2 + insert.len() * 2 + 14);
        let held_mods = inject::release_held_mods(self.hkl, &mut inputs);
        inject::backspaces(backspaces, self.hkl, &mut inputs);
        inject::unicode_text(&insert, MARK_OURS, &mut inputs);
        inject::restore_held_mods(&held_mods, self.hkl, &mut inputs);
        if let Boundary::Key(_) = boundary {
            self.boundary_inputs(&boundary, &mut inputs);
        }
        let t0 = qpc::now();
        let n = inject::send(&inputs);
        let dt = qpc::ticks_to_us(qpc::now() - t0) as u32;
        hook::arm_undo(undoable);
        let held = self.release_hold();
        if held > 0 {
            hook::arm_undo(false);
        }
        STATS.corrections.fetch_add(1, Ordering::Relaxed);
        STATS.last_send_us.store(dt, Ordering::Relaxed);
        STATS.send_us_max.fetch_max(dt, Ordering::Relaxed);
        if let Ok(mut r) = self.shared.recent.lock() {
            r.push_front(Recent { typed, corrected, app: self.snapshot.app_key.clone() });
            r.truncate(10);
        }
        vlog!("correction: {kind:?} {reason:?}, {} events ({}/{} sent) in {dt} µs, {held} keys held", inputs.len(), n, inputs.len());
    }

    /// Drain the zero-alloc hold ring under `HOLD_LOCK`; replay held keys; release the hold.
    /// Returns the number of held keys replayed.
    fn release_hold(&mut self) -> usize {
        let mut total = 0usize;
        let mut buf = [Ev { t: 0, seq: 0, vk: 0, scan: 0, flags: 0, up: false, kind: hook::Kind::Held, ret: i32::MIN, chars: [0; 4], caps: false, shift: false, hkl: 0, fg: 0 }; hook::HELD_CAP];
        loop {
            let (n, released) = hook::drain_held(&mut buf);
            if released {
                return total;
            }
            total += n;
            let inputs: Vec<_> = buf[..n].iter().map(|e| inject::replay_event(e.vk, e.scan, e.flags & 1 != 0, e.up, MARK_REPLAY)).collect();
            inject::send(&inputs);
        }
    }

    // --- learning ----------------------------------------------------------------------------

    fn learn_all(&mut self, out: Vec<Action>) {
        for a in out {
            if let Action::Learn(l) = a {
                self.learn(l);
            }
        }
    }

    fn learn(&mut self, l: Learn) {
        let Some(engine) = &mut self.engine else { return };
        if self.snapshot.via_link() && matches!(l, Learn::WordTyped { .. }) {
            // (WoW: with the chat closed the letters are movement and abilities, not words;
            // only corrections and reverts, which the strip confirmed, teach anything)
            return;
        }
        engine.set_now(unix_now());
        let app = self.snapshot.app_key.clone();
        match l {
            Learn::Phrase { text, start, app } => {
                engine.learn_phrases(&text, start, app.as_deref());
            }
            Learn::SentenceRevert(pairs) => {
                STATS.reverts_retyped.fetch_add(1, Ordering::Relaxed);
                vlog!("sentence fix undone: {} words left as typed this session", pairs.len());
                for (typed, fixed) in pairs {
                    self.second_reverted.insert((typed.to_lowercase(), fixed.to_lowercase()));
                    if let Some(h) = &self.second {
                        h.send(crate::second_look::Job::Reverted(typed, fixed));
                    }
                }
                return;
            }
            Learn::Correction { typed, corrected } => engine.on_correction(&typed, &corrected),
            Learn::Reject { typed, corrected } => {
                engine.on_reject(&typed, &corrected);
                vlog!("undo: the change stops for the session");
                return;
            }
            Learn::SelfCorrection { typed, intended } => {
                engine.on_self_correction(&typed, &intended);
                vlog!("undo, then fixed by hand: that fix is preferred next time");
            }
            Learn::Revert { typed, corrected } => {
                STATS.reverts_retyped.fetch_add(1, Ordering::Relaxed);
                match engine.on_revert(&typed, &corrected) {
                    RevertOutcome::Learned(w) => {
                        log!("learned: a word stays as typed (reverted {} times)", engine.params().reverts_to_learn);
                        self.shared.toast("Learned", &format!("'{w}' stays as you type it"));
                    }
                    RevertOutcome::Casing(w) => {
                        log!("learned: a casing");
                        self.shared.toast("Learned", &format!("'{w}' keeps this casing"));
                    }
                    RevertOutcome::Session => vlog!("revert: suppressed for the session"),
                }
            }
            Learn::WordTyped { word, stats } => {
                STATS.words_typed.fetch_add(1, Ordering::Relaxed);
                let stats: TypingStats = stats;
                match engine.on_word_typed(&word, Some(stats), Some(&app).filter(|a| !a.is_empty()).map(|a| a.as_str())) {
                    TypedOutcome::Learned { .. } => log!("learned: a word typed confidently"),
                    TypedOutcome::AppWord(_) => vlog!("learned: an app word"),
                    TypedOutcome::Nothing => {}
                }
            }
        }
        self.ever_dirty = true;
        self.learned.mark(self.shared.now_ms());
    }

    /// (In incognito the machine emits no learning at all, so what is saved here never holds
    /// anything typed while it was on.)
    fn save_learned(&mut self, now: bool) {
        let Some(engine) = &self.engine else { return };
        let text = engine.personal().learned_text();
        let path = store::learned_path();
        if let Some(e) = &mut self.engine
            && e.phrases_mut().take_dirty()
        {
            let p = e.phrases().to_text();
            if now {
                if let Err(err) = store::save_learned_now_dpapi(&store::phrases_path(), &p) {
                    log!("phrases not saved: {err}");
                }
            } else {
                store::save_learned_async(&store::phrases_path(), &p);
            }
        }
        if now {
            if let Err(e) = store::save_learned_now_dpapi(&path, &text) {
                log!("learned data not saved: {e}");
            }
        } else {
            store::save_learned_async(&path, &text);
        }
        self.sync_second();
    }

    fn reload_words(&mut self) {
        let Some(engine) = &mut self.engine else { return };
        let learned = engine.personal().learned_text();
        engine.reset_personal();
        engine.personal_mut().load_learned(&learned);
        let text = store::load_words(&store::words_path());
        engine.personal_mut().load_user_list(&text);
        engine.on_session_start();
        log!("words.txt reloaded");
        self.sync_second();
    }

    // --- housekeeping (no timers: runs after each message) -----------------------------------

    fn housekeeping(&mut self) {
        let now = self.shared.now_ms();
        if self.learned.take_due(now) {
            self.save_learned(false);
        }
        if self.words.changed(now) {
            self.reload_words();
        }
        let paused_over = {
            let st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
            st.paused_until.is_some_and(|t| Instant::now() >= t)
        };
        if paused_over {
            self.shared.status.lock().unwrap_or_else(|e| e.into_inner()).paused_until = None;
            log!("pause over");
            self.apply();
            self.shared.refresh_tray();
        }
        let second = now / 1000;
        if second != self.last_health_s && self.hook.installed() {
            self.last_health_s = second;
            if self.health.sample(second, STATS.callbacks.load(Ordering::Relaxed), STATS.slow.load(Ordering::Relaxed)) {
                let why = format!("turned itself off: the keyboard hook stayed slow for a minute (p99 over {} µs)", STATS.slow_threshold_us.load(Ordering::Relaxed));
                log!("{why}; {}", STATS.summary());
                {
                    let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    st.problem = Some(why.clone());
                }
                self.apply();
                self.shared.toast("WinAutocorrect is off", &why);
                self.shared.refresh_tray();
                self.health = Health::new();
            }
        }
        // (Windows removes a hook only when it is too slow on an event: with no input since the
        // last probe there is nothing to check. That also keeps a locked PC, where a probe cannot
        // be delivered, from reinstalling the hook every 30 s.)
        if self.hook.installed() && self.last_probe.elapsed() >= PROBE_EVERY && last_input_tick() != Some(self.probe_input) {
            self.probe();
            // (read after the probe: its own injected key counts as input)
            self.probe_input = last_input_tick().unwrap_or(0);
        }
    }

    /// A marked key-up of an unassigned VK must come back through the hook within 150 ms;
    /// otherwise Windows removed the hook and it is reinstalled (M0-keys §5).
    fn probe(&mut self) {
        self.last_probe = Instant::now();
        let before = hook::PROBES_SEEN.load(Ordering::Relaxed);
        STATS.probes_sent.fetch_add(1, Ordering::Relaxed);
        inject::probe();
        let deadline = Instant::now() + PROBE_WAIT;
        loop {
            if hook::PROBES_SEEN.load(Ordering::Relaxed) > before {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.rx.recv_timeout(left) {
                Ok(Msg::Key(e)) if e.kind == hook::Kind::Probe => {
                    STATS.queue_pop();
                    STATS.probes_seen.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                Ok(m) => self.pending.push_back(m),
                Err(_) => break,
            }
        }
        log!("hook probe missed: reinstalling the hook");
        STATS.hook_reinstalls.fetch_add(1, Ordering::Relaxed);
        self.hook.uninstall();
        if !self.hook.install() {
            let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
            st.problem = Some("the keyboard hook could not be reinstalled".into());
            drop(st);
            self.apply();
            self.shared.refresh_tray();
        }
    }
}

/// The tick of the last keyboard or mouse input anywhere in the session (ours included).
fn last_input_tick() -> Option<u32> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&mut li) }.as_bool().then_some(li.dwTime)
}
