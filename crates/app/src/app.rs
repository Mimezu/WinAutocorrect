//! Wiring: the data folder, the settings, the engine's data, the user's files, then the
//! threads (writer, hook, engine, context, hotkey) and the tray on the main thread. Engine
//! data is looked for in `data\` beside the exe, then `%LOCALAPPDATA%\WinAutocorrect\data`,
//! then the repo's `data\build\bin` (an exe still in this repo's `target`). Missing data makes the
//! tray say "problem", the app stays harmless (no hook) and, unless `auto_download_data` is off,
//! downloads it.
//! Doc: docs/APP.md.

use std::path::PathBuf;
use std::sync::Arc;

use engine::{DataSet, Engine, Params};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;

use crate::core::{self, Cmd, Shared};
use crate::settings::{Settings, data_dir, writer};
use crate::store;
use crate::sys::{context, hook, hotkey, layout, secret};
use crate::{log, tray};

pub struct Options {
    /// `--tray`: start without opening anything.
    pub start_hidden: bool,
    pub verbose: bool,
    /// `--settings-only`: the settings window alone (engine loaded, no hook, no tray, no
    /// hotkey, no context thread); returns when it closes. For visual checks.
    pub settings_only: bool,
    /// `--settings-only PAGE` (general, correction, languages, words, apps, shortcuts, privacy, advanced).
    pub page: Option<crate::ui::settings::Page>,
}

/// Where the engine's data files are: the first folder that holds `lexicon.fst`.
pub fn engine_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("data"));
    }
    candidates.push(data_dir().join("data"));
    if let Some(dev) = dev_data_dir() {
        candidates.push(dev);
    }
    candidates.into_iter().find(|d| d.join("lexicon.fst").is_file())
}

/// The repo's `data\build\bin`, only for an exe built in this repo and still in its `target`
/// folder: a published copy (or one copied elsewhere) never reads the build machine's paths.
fn dev_data_dir() -> Option<PathBuf> {
    Some(dev_repo()?.join("data").join("build").join("bin"))
}

/// This repo's root, only for an exe still in its `target` folder.
pub fn dev_repo() -> Option<PathBuf> {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let repo = repo.canonicalize().ok()?;
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.starts_with(repo.join("target")).then_some(repo)
}

/// Load the engine with the user's lists. `Err` says what is missing.
pub fn load_engine(settings: &Settings) -> Result<Engine, String> {
    let dir = engine_dir().ok_or("no engine data: put the data folder beside WinAutocorrect.exe")?;
    let t0 = std::time::Instant::now();
    let data = DataSet::load(&dir).map_err(|e| format!("engine data in {}: {e}", dir.display()))?;
    let params = Params { reverts_to_learn: settings.reverts(), accent_cross: settings.cross_language_accents, ..Params::default() }.with_strength(settings.strength);
    let mut engine = Engine::new(data, params);
    let learned_path = store::learned_path();
    match store::load_learned(&learned_path, &secret::Dpapi) {
        Some(text) => {
            engine.personal_mut().load_learned(&text);
            log!("learned data loaded: {} words", engine.personal().learned().count());
        }
        None => {
            if learned_path.exists() {
                log!("learned.dat could not be read (another account, or damaged): starting fresh");
            }
        }
    }
    if let Some(text) = store::load_learned(&store::phrases_path(), &secret::Dpapi) {
        *engine.phrases_mut() = engine::Phrases::from_text(&text);
        log!("phrases loaded: {} contexts", engine.phrases().len());
    }
    let words = store::load_words(&store::words_path());
    engine.personal_mut().load_user_list(&words);
    engine.on_session_start();
    log!("engine ready from {} in {:.0} ms ({} MB mapped)", dir.display(), t0.elapsed().as_secs_f64() * 1e3, engine.data().size_bytes() >> 20);
    Ok(engine)
}

/// The app: returns when the tray says Quit.
pub fn run(opts: Options) -> i32 {
    // physical pixels everywhere, before any window: the WoW strip grab (sys/wowcap.rs) reads
    // the screen at the client corner's real coordinates (winit asks for the same context later)
    let dpi = crate::sys::wowcap::dpi_aware();
    // (--settings-only runs beside the resident app: it appends to the log instead of rotating it)
    crate::log::init(opts.verbose, !opts.settings_only);
    if !dpi {
        log!("DPI awareness could not be set (a manifest or a policy decided first)");
    }
    log!("WinAutocorrect {} starting{} (data in {})", env!("CARGO_PKG_VERSION"), if opts.start_hidden { " (--tray)" } else { "" }, data_dir().display());
    let mut settings = Settings::load();
    if !opts.settings_only && settings.apply_start_default() {
        log!("start with Windows: {}", if crate::sys::autostart::current().is_some() { "already on" } else { "on (the new default)" });
        settings.save();
    }
    if settings.verbose_log {
        crate::log::set_verbose(true);
    }
    let _ = writer();
    let shared = Arc::new(Shared::new(settings.clone()));
    let (tx, rx) = std::sync::mpsc::channel();
    shared.set_tx(tx.clone());

    // an update staged by the last check moves in before anything opens its files
    crate::sys::download::apply_staged(&crate::sys::download::target_dir(), crate::data::MANIFEST_NAME);
    crate::sys::download::apply_staged(&crate::sys::download::model_dir(), crate::data::SENTENCE_MANIFEST_NAME);
    let updated_from = crate::sys::update::updated_from();
    if let Some(v) = &updated_from {
        log!("updated from {v}");
    }
    let data_updated = crate::sys::update::data_updated();
    if let Some(what) = &data_updated {
        log!("restarted for new {what}");
    }
    let engine = match load_engine(&settings) {
        Ok(e) => Some(e),
        Err(why) => {
            log!("{why}");
            let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
            st.data_missing = engine_dir().is_none();
            st.problem = Some(if st.data_missing { "data missing (tray menu: Download data…)".to_string() } else { why });
            None
        }
    };

    // the foreground layout is learned before the hook goes in (flag 0 on this thread, once)
    let hkl = unsafe { GetKeyboardLayout(0).0 as isize };
    let table = layout::learn(hkl);
    log!("layout {}: {} dead keys, {} compositions", layout::hkl_name(hkl), table.dead.len(), table.compose.len());

    if opts.settings_only {
        // the window alone: the engine thread answers its lists, the hook stays out
        shared.no_hook.store(true, std::sync::atomic::Ordering::Relaxed);
        let hook = hook::start(tx.clone());
        core::start(shared.clone(), rx, hook, engine, hkl, table);
        log!("--settings-only: no hook, tray, hotkey or context thread");
        let code = crate::ui::run_standalone(shared.clone(), opts.page);
        core::shutdown(&shared);
        log!("bye");
        return code;
    }

    // (the hotkey thread first: the engine thread registers the shortcut when it applies the settings)
    {
        let s1 = shared.clone();
        let s2 = shared.clone();
        hotkey::start(move |_id| s1.send(Cmd::Toggle), move |status| s2.send(Cmd::HotkeyStatus(status.iter().find_map(|(_, _, e)| e.clone()))));
    }
    let hook = hook::start(tx.clone());
    core::start(shared.clone(), rx, hook, engine, hkl, table);
    context::start(shared.clone());

    // a fresh install: fetch the engine data by itself (Settings › Privacy & data can turn it off)
    let missing = shared.status.lock().map(|s| s.data_missing).unwrap_or(false);
    // (then the sentence model, about 620 MB, in the background: corrections start before it)
    let model = crate::sys::download::model_wanted(&settings);
    if missing && settings.auto_download_data {
        log!("engine data missing: downloading it (auto_download_data)");
        shared.toast("Getting WinAutocorrect ready", if model { "Downloading its dictionaries (about 24 MB, once): it starts correcting when they are in place. The sentence model (about 620 MB) follows in the background." } else { "Downloading its dictionaries (about 24 MB, once). It starts correcting when they are in place." });
        shared.send(Cmd::DownloadData);
    } else if model && settings.auto_download_data && dev_repo().is_none() {
        log!("sentence model missing: downloading it (auto_download_data)");
        shared.send(Cmd::DownloadModel);
    }

    // first run: the WoW name import is offered once (a balloon), when the game is installed;
    // the settings window offers it too while the flag is unset, and the page always has it
    if !settings.wow_import_offered && crate::ui::pages::wow_root(&shared).join("_forever_").is_dir() {
        shared.toast("Import your WoW character names?", "Settings › Names & words adds them, so they are never corrected.");
        let mut s = shared.settings.lock().unwrap_or_else(|e| e.into_inner());
        s.wow_import_offered = true;
        s.save();
    }

    if let Some(v) = updated_from {
        shared.toast(&format!("WinAutocorrect updated to {}", env!("CARGO_PKG_VERSION")), &format!("It replaced version {v}, by itself. Release notes: github.com/Mimezu/WinAutocorrect/releases"));
    }
    if let Some(what) = data_updated {
        shared.toast("WinAutocorrect updated", &format!("Now using the new {what}. Release notes: github.com/Mimezu/WinAutocorrect/releases"));
    }
    crate::sys::update::start(shared.clone());

    let code = tray::run(shared.clone());
    crate::ui::quit();
    core::shutdown(&shared);
    log!("bye");
    code
}
