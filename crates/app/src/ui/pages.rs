//! The controls that are not a plain option (05 §1.1: WowHelper's page-frame helpers for what is
//! not an option list): the words.txt editor, the learned words list, the WoW name import, the
//! per-app rules table with the running apps, the World of Warcraft mode and its addon install,
//! the engine data on disk and its download, and the live health. Everything that touches the
//! engine's memory goes through `Cmd` to the engine thread; the WoW list keeps nothing until the
//! user confirms.
//! Pure parts (tested): the import list (nothing before confirm), the learned filter, the
//! relative times, the rule bookkeeping of the Apps page, the addon copy.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use egui::{Color32, FontId, Margin, RichText, TextEdit, vec2};
use engine::personal::{Learned, Source};

use super::settings::{Confirm, Ed};
use super::theme::{self, DIM, MUTED, chip, icon, icon_button, note, section, small_button, small_button_enabled, status};
use crate::apps::{Mode, Rule, RuleKind};
use crate::core::{Cmd, Forget, Shared, unix_now};
use crate::stats::STATS;
use crate::store::{self, FileWatch};
use crate::sys::process::RunningApp;
use crate::wownames::{self, Candidate};

/// The window's state for these controls.
pub struct State {
    pub words: WordsEditor,
    pub learned: LearnedView,
    pub wow: WowImport,
    pub apps: AppsView,
    /// The last export's result line.
    pub export: Option<(String, bool)>,
    /// The last addon install's result line (the Apps page).
    pub wow_link: Option<(String, bool)>,
}

impl State {
    pub fn new(shared: &Arc<Shared>) -> State {
        State { words: WordsEditor::load(), learned: LearnedView::default(), wow: WowImport::new(wow_root(shared)), apps: AppsView::default(), export: None, wow_link: None }
    }
}

/// The WoW install root the import scans (the setting, else the default).
pub fn wow_root(shared: &Shared) -> std::path::PathBuf {
    let s = shared.settings.lock().map(|s| s.wow_root.trim().to_string()).unwrap_or_default();
    if s.is_empty() { wownames::default_root() } else { std::path::PathBuf::from(s) }
}

/// "just now", "today", "yesterday", "3 days ago" from unix seconds.
pub fn ago(then: u64, now: u64) -> String {
    let d = now.saturating_sub(then);
    match d {
        0..=120 => "just now".into(),
        _ if d < 86_400 => "today".into(),
        _ if d < 2 * 86_400 => "yesterday".into(),
        _ if d < 60 * 86_400 => format!("{} days ago", d / 86_400),
        _ => format!("{} months ago", d / (30 * 86_400)),
    }
}

/// The source in words.
pub fn source_words(s: Source) -> &'static str {
    match s {
        Source::Manual => "your list",
        Source::Imported => "imported",
        Source::Reverted => "kept as typed",
        Source::ConfidentUse => "typed confidently",
    }
}

// ───────────────────────── words.txt ─────────────────────────

/// The user's list, edited in place: plain text, saved 1 s after the last change, re-read when
/// the window gets the focus and the file changed on disk (a hand edit).
pub struct WordsEditor {
    pub text: String,
    saved: String,
    watch: FileWatch,
    dirty_since: Option<Instant>,
    pub status: Option<(String, bool)>,
}

impl WordsEditor {
    pub fn load() -> WordsEditor {
        let path = store::words_path();
        let text = store::load_words(&path);
        WordsEditor { saved: text.clone(), text, watch: FileWatch::new(path, 0), dirty_since: None, status: None }
    }

    /// The file changed under us (a hand edit) and nothing is being typed here: take it.
    pub fn reload_if_changed(&mut self, now_ms: u64) {
        if self.dirty_since.is_none() && self.watch.changed(now_ms) {
            self.text = store::load_words(&store::words_path());
            self.saved = self.text.clone();
            self.status = Some(("Reloaded from disk".into(), true));
        }
    }

    /// Lines that are entries (not blank, not comments).
    pub fn entries(&self) -> usize {
        self.text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).count()
    }

    pub fn dirty(&self) -> bool {
        self.dirty_since.is_some() || self.text != self.saved
    }

    pub fn save_now(&mut self, shared: &Shared) {
        let path = store::words_path();
        match crate::settings::writer().save_and_wait(path, self.text.as_bytes().to_vec()) {
            Ok(()) => {
                self.saved = self.text.clone();
                self.watch.written();
                self.dirty_since = None;
                self.status = Some((format!("Saved · {} entries", self.entries()), true));
                shared.send(Cmd::ReloadWords);
            }
            Err(e) => self.status = Some((e, false)),
        }
    }
}

pub fn words_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let shared = ed.v.shared.clone();
    let w = &mut ed.v.pages.words;
    if ed.v.focus_gained {
        w.reload_if_changed(shared.now_ms());
    }
    egui::ScrollArea::vertical().id_salt("words-editor").max_height(220.0).show(ui, |ui| {
        let r = ui.add(TextEdit::multiline(&mut w.text).font(FontId::monospace(12.0)).desired_width(f32::INFINITY).desired_rows(8).margin(Margin::symmetric(8, 6)).hint_text(RichText::new("Thrallmar\niOS!\nteh => the").color(theme::TEXT3)));
        if r.changed() {
            w.dirty_since = Some(Instant::now());
            w.status = None;
        }
    });
    if let Some(t) = w.dirty_since {
        if t.elapsed() >= Duration::from_secs(1) {
            w.save_now(&shared);
        } else {
            ui.ctx().request_repaint_after(Duration::from_secs(1) - t.elapsed());
        }
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if small_button(ui, "Open in editor").clicked() {
            if w.dirty_since.is_some() {
                w.save_now(&shared);
            }
            crate::sys::window::open_path(&store::words_path());
        }
        match &w.status {
            Some((t, ok)) => status(ui, t.clone(), if *ok { theme::GREEN } else { theme::RED }),
            None if w.dirty_since.is_some() => status(ui, "Saving…", theme::TEXT3),
            None => note(ui, format!("{} entries · one per line · # starts a comment", w.entries()), DIM),
        }
    });
}

// ───────────────────────── learned words ─────────────────────────

#[derive(Default)]
pub struct LearnedView {
    pub rows: Vec<Learned>,
    pub filter: String,
    /// Fetch again from the engine thread (after a change, or never fetched).
    pub stale: bool,
    fetched: bool,
    pub error: Option<String>,
}

impl LearnedView {
    fn refresh(&mut self, shared: &Shared) {
        let (tx, rx) = std::sync::mpsc::channel();
        shared.send(Cmd::LearnedList(tx));
        match rx.recv_timeout(Duration::from_millis(700)) {
            Ok(mut rows) => {
                rows.sort_by(|a, b| b.last_seen.cmp(&a.last_seen).then_with(|| a.word.cmp(&b.word)));
                self.rows = rows;
                self.error = None;
            }
            Err(_) => self.error = Some("The engine did not answer (no data loaded?)".into()),
        }
        self.fetched = true;
        self.stale = false;
    }

    /// The rows the filter keeps: every word of the filter in the word, the source or the group.
    pub fn filtered(&self) -> Vec<&Learned> {
        let q = self.filter.trim().to_lowercase();
        self.rows
            .iter()
            .filter(|l| {
                if q.is_empty() {
                    return true;
                }
                let hay = format!("{} {} {}", l.word.to_lowercase(), source_words(l.source), l.group.as_deref().unwrap_or("")).to_lowercase();
                q.split_whitespace().all(|w| hay.contains(w))
            })
            .collect()
    }

    /// The import groups present, with their sizes.
    pub fn groups(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = vec![];
        for g in self.rows.iter().filter_map(|l| l.group.as_deref()) {
            match out.iter_mut().find(|(n, _)| n == g) {
                Some(e) => e.1 += 1,
                None => out.push((g.to_string(), 1)),
            }
        }
        out.sort();
        out
    }
}

pub fn learned_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let shared = ed.v.shared.clone();
    let lv = &mut ed.v.pages.learned;
    if !lv.fetched || lv.stale || ed.v.focus_gained {
        lv.refresh(&shared);
    }
    if let Some(e) = &lv.error {
        status(ui, e.clone(), theme::RED);
        return;
    }
    let now = unix_now();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let w = (ui.available_width() - 140.0).max(120.0);
        ui.add(TextEdit::singleline(&mut lv.filter).hint_text(RichText::new("Search").color(theme::TEXT3)).desired_width(w).margin(Margin::symmetric(8, 5)));
        ui.label(RichText::new(format!("{} words", lv.rows.len())).size(12.0).color(MUTED));
    });
    let groups = lv.groups();
    if !groups.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (g, n) in &groups {
                if small_button(ui, &format!("Remove \u{201c}{g}\u{201d} ({n})")).clicked() {
                    ed.v.confirm = Some(Confirm::ForgetGroup(g.clone()));
                }
            }
        });
    }
    let rows: Vec<Learned> = lv.filtered().into_iter().cloned().collect();
    if rows.is_empty() {
        ui.add_space(6.0);
        note(ui, if lv.rows.is_empty() { "Nothing learned yet. A word you keep as typed twice, or type confidently three times, lands here." } else { "No match" }, DIM);
        return;
    }
    let mut delete: Option<String> = None;
    egui::ScrollArea::vertical().id_salt("learned-list").max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
        let w = ui.available_width();
        for l in &rows {
            let (rect, _) = ui.allocate_exact_size(vec2(w, theme::ROW_H), egui::Sense::hover());
            let p = ui.painter();
            let y = rect.center().y;
            p.text(egui::pos2(rect.left() + 4.0, y), egui::Align2::LEFT_CENTER, &l.word, FontId::proportional(13.0), theme::TEXT);
            let mut meta = source_words(l.source).to_string();
            if let Some(g) = &l.group {
                meta.push_str(&format!(" · {g}"));
            }
            if l.forced_casing {
                meta.push_str(" · this casing");
            }
            p.text(egui::pos2(rect.left() + (w * 0.38).max(150.0), y), egui::Align2::LEFT_CENTER, meta, FontId::proportional(11.5), MUTED);
            p.text(egui::pos2(rect.right() - 150.0, y), egui::Align2::RIGHT_CENTER, format!("{}×", l.count), FontId::proportional(11.5), MUTED);
            p.text(egui::pos2(rect.right() - 36.0, y), egui::Align2::RIGHT_CENTER, ago(l.last_seen, now), FontId::proportional(11.5), MUTED);
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, y), vec2(22.0, 22.0))));
            if icon_button(&mut b, icon::DELETE, "Forget this word").clicked() {
                delete = Some(l.word.clone());
            }
        }
    });
    if let Some(w) = delete {
        shared.send(Cmd::Forget(Forget::Word(w.clone())));
        lv.rows.retain(|l| l.word != w);
        ed.v.toasts.push(format!("\u{201c}{w}\u{201d} forgotten"), true);
    }
}

// ───────────────────────── the WoW import ─────────────────────────

/// One name on the import list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportItem {
    pub name: String,
    pub count: u32,
    pub on: bool,
}

/// What the scan worker sends back.
pub struct Scan {
    pub files: usize,
    pub items: Vec<ImportItem>,
    pub root_missing: bool,
}

/// The import group's name (removable as one).
pub const WOW_GROUP: &str = "WoW";

/// The import list: scanned on a worker thread, shown with checkboxes, saved only when
/// `confirm` is called (and then only the checked names).
pub struct WowImport {
    pub root: String,
    running: Option<Receiver<Scan>>,
    pub scanned: Option<(usize, bool)>,
    pub items: Vec<ImportItem>,
    /// What the last confirmation sent off, for the status line.
    pub imported: Option<usize>,
    pub error: Option<String>,
}

impl WowImport {
    pub fn new(root: std::path::PathBuf) -> WowImport {
        WowImport { root: root.display().to_string(), running: None, scanned: None, items: vec![], imported: None, error: None }
    }

    /// The list from candidates: every name checked, the most seen first.
    pub fn set_candidates(&mut self, files: usize, candidates: Vec<Candidate>) {
        self.items = candidates.into_iter().map(|c| ImportItem { name: c.name, count: c.count, on: true }).collect();
        self.scanned = Some((files, false));
        self.imported = None;
    }

    pub fn selected(&self) -> Vec<String> {
        self.items.iter().filter(|i| i.on).map(|i| i.name.clone()).collect()
    }

    pub fn set_all(&mut self, on: bool) {
        for i in &mut self.items {
            i.on = on;
        }
    }

    /// The user confirmed: the checked names leave the list and are returned for the engine
    /// thread (`Cmd::ImportNames`). Nothing is saved before this.
    pub fn confirm(&mut self) -> Option<(String, Vec<String>)> {
        let names = self.selected();
        if names.is_empty() {
            return None;
        }
        self.items.retain(|i| !i.on);
        self.imported = Some(names.len());
        Some((WOW_GROUP.to_string(), names))
    }

    /// Scan on a worker thread: the files, the harvest, then the engine says which names are
    /// plain words (or already known) so they drop out.
    pub fn start(&mut self, shared: &Arc<Shared>) {
        if self.running.is_some() {
            return;
        }
        let root = std::path::PathBuf::from(self.root.trim());
        let (tx, rx) = std::sync::mpsc::channel::<Scan>();
        self.running = Some(rx);
        self.error = None;
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("wow-scan".into())
            .spawn(move || {
                let r = scan(&root, &shared);
                let _ = tx.send(r);
                super::wake();
            })
            .ok();
    }

    /// Take the worker's answer when it is in.
    fn poll(&mut self) {
        let Some(rx) = &self.running else { return };
        match rx.try_recv() {
            Ok(scan) => {
                self.running = None;
                if scan.root_missing {
                    self.error = Some(format!("No WoW client found under {}", self.root.trim()));
                    self.scanned = None;
                } else {
                    let n = scan.files;
                    self.items = scan.items;
                    self.scanned = Some((n, false));
                    self.imported = None;
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.running = None;
                self.error = Some("The scan stopped".into());
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
}

fn scan(root: &std::path::Path, shared: &Shared) -> Scan {
    let root_missing = !wownames::CLIENTS.iter().any(|c| root.join(c).is_dir());
    if root_missing {
        return Scan { files: 0, items: vec![], root_missing };
    }
    let files = wownames::saved_variables_files(root);
    let h = wownames::harvest(&files);
    let all = h.candidates(&|_| false);
    // the engine knows the lexicon and what is already learned
    let (tx, rx): (Sender<Vec<bool>>, Receiver<Vec<bool>>) = std::sync::mpsc::channel();
    shared.send(Cmd::KnownWords(all.iter().map(|c| c.name.to_lowercase()).collect(), tx));
    let known = rx.recv_timeout(Duration::from_secs(3)).unwrap_or_default();
    let items = all.into_iter().enumerate().filter(|(i, _)| !known.get(*i).copied().unwrap_or(false)).map(|(_, c)| ImportItem { name: c.name, count: c.count, on: true }).collect();
    Scan { files: h.files, items, root_missing: false }
}

pub fn wow_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let shared = ed.v.shared.clone();
    let wi = &mut ed.v.pages.wow;
    wi.poll();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let w = (ui.available_width() - 80.0).max(120.0);
        let r = ui.add(TextEdit::singleline(&mut wi.root).desired_width(w).margin(Margin::symmetric(8, 5)).hint_text(RichText::new(wownames::default_root().display().to_string()).color(theme::TEXT3)));
        if r.changed() {
            let root = wi.root.trim();
            ed.s.wow_root = if root == wownames::default_root().display().to_string() { String::new() } else { root.to_string() };
        }
        if small_button_enabled(ui, wi.running.is_none(), if wi.scanned.is_some() { "Scan again" } else { "Scan" }).clicked() {
            wi.start(&shared);
        }
    });
    if wi.running.is_some() {
        status(ui, "Scanning the saved variables…", theme::TEXT3);
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        return;
    }
    if let Some(e) = &wi.error {
        status(ui, e.clone(), theme::RED);
        return;
    }
    let Some((files, _)) = wi.scanned else {
        note(ui, "Names of your characters, guilds and realms, so they are never corrected.", DIM);
        return;
    };
    if let Some(n) = wi.imported {
        status(ui, format!("{n} names added as the group \u{201c}{WOW_GROUP}\u{201d} (Learned words removes it)"), theme::GREEN);
    }
    if wi.items.is_empty() {
        note(ui, format!("{files} files read; nothing new to add."), DIM);
        return;
    }
    let chosen = wi.items.iter().filter(|i| i.on).count();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new(format!("{} names in {files} files · {chosen} chosen", wi.items.len())).size(12.0).color(MUTED));
        if small_button(ui, "All").clicked() {
            wi.set_all(true);
        }
        if small_button(ui, "None").clicked() {
            wi.set_all(false);
        }
    });
    egui::ScrollArea::vertical().id_salt("wow-import").max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
        let w = ui.available_width();
        for it in &mut wi.items {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.add(egui::Checkbox::new(&mut it.on, RichText::new(&it.name).size(13.0).color(theme::TEXT)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(w * 0.0 + 8.0);
                    ui.label(RichText::new(format!("{}×", it.count)).size(11.5).color(MUTED));
                });
            });
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let b = ui.add_enabled(chosen > 0, egui::Button::new(RichText::new(format!("Add {chosen} names")).size(12.0).color(Color32::WHITE)).fill(theme::ACCENT.gamma_multiply(0.8)).min_size(vec2(0.0, 26.0)));
        if b.clicked()
            && let Some((group, names)) = wi.confirm()
        {
            let n = names.len();
            shared.send(Cmd::ImportNames { group, names });
            ed.v.pages.learned.stale = true;
            ed.v.toasts.push(format!("{n} WoW names added"), true);
        }
        note(ui, "Nothing is saved until you click", DIM);
    });
}

// ───────────────────────── per-app rules ─────────────────────────

#[derive(Default)]
pub struct AppsView {
    pub running: Vec<RunningApp>,
    listed: bool,
}

/// The kind's words on the Apps page.
pub fn kind_words(k: RuleKind) -> &'static str {
    match k {
        RuleKind::User => "yours",
        RuleKind::Game => "Games (the hook comes out while one is in front)",
        RuleKind::PasswordManager => "Password managers",
        RuleKind::Remote => "Remote desktops and virtual machines",
        RuleKind::System => "Lock screen, UAC",
        RuleKind::Terminal => "Terminals (off; one click to enable)",
        RuleKind::Editor => "Code editors (off; one click to enable)",
        RuleKind::Chat => "Chat apps (Enter sends)",
    }
}

/// A user rule that targets the same thing as a default (its exe or product).
pub fn user_rule_for<'a>(rules: &'a [Rule], target: &Rule) -> Option<&'a Rule> {
    rules.iter().find(|r| r.exe.is_some() && r.exe.as_deref().map(|e| e.to_lowercase()) == target.exe.as_deref().map(|e| e.to_lowercase()) || r.product.is_some() && r.product.as_deref().map(|e| e.to_lowercase()) == target.product.as_deref().map(|e| e.to_lowercase()))
}

/// Every default of a kind enabled with one click (a user rule per exe), or disabled again.
pub fn enable_kind(rules: &mut Vec<Rule>, defaults: &[Rule], kind: RuleKind, on: bool) {
    if on {
        for d in defaults.iter().filter(|d| d.kind == kind) {
            if user_rule_for(rules, d).is_none() {
                rules.insert(0, Rule { mode: Mode::Correct, kind, ..d.clone() });
            }
        }
    } else {
        rules.retain(|r| !(r.kind == kind && r.mode.corrects()));
    }
}

/// Every default of the kind has a user rule that corrects.
pub fn kind_enabled(rules: &[Rule], defaults: &[Rule], kind: RuleKind) -> bool {
    defaults.iter().filter(|d| d.kind == kind).all(|d| user_rule_for(rules, d).is_some_and(|r| r.mode.corrects()))
}

fn mode_chips(ui: &mut egui::Ui, mode: &mut Mode) {
    ui.spacing_mut().item_spacing.x = 4.0;
    // (a WoW link rule keeps its third choice; the Games row above sets them all at once)
    let choices: &[(Mode, &str)] = if mode.via_link() { &[(Mode::Off, "Off"), (Mode::Correct, "Correct"), (Mode::Link, "Via link")] } else { &[(Mode::Off, "Off"), (Mode::Correct, "Correct")] };
    for (m, l) in choices {
        if chip(ui, *mode == *m, l).clicked() {
            *mode = *m;
        }
    }
}

pub fn rules_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let defaults = ed.v.shared.defaults.clone();
    // yours
    section(ui, "Your rules");
    ui.add_space(4.0);
    if ed.s.rules.is_empty() {
        note(ui, "None yet. Add one from the running apps below, or from the tray: Off in this app.", DIM);
    }
    let mut remove: Option<usize> = None;
    for i in 0..ed.s.rules.len() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let r = &mut ed.s.rules[i];
            let label = r.label();
            ui.label(RichText::new(&label).size(13.0).color(theme::TEXT));
            if let Some(t) = &r.title {
                ui.label(RichText::new(format!("title has \u{201c}{t}\u{201d}")).size(11.5).color(MUTED));
            }
            if r.kind != RuleKind::User {
                ui.label(RichText::new(kind_words(r.kind).split(' ').next().unwrap_or("").to_lowercase()).size(11.0).color(DIM));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, icon::DELETE, "Remove the rule").clicked() {
                    remove = Some(i);
                }
                mode_chips(ui, &mut r.mode);
            });
        });
    }
    if let Some(i) = remove {
        ed.s.rules.remove(i);
    }
    // the running apps
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        section(ui, "Running apps");
        if icon_button(ui, icon::REFRESH, "Refresh").clicked() || !ed.v.pages.apps.listed {
            ed.v.pages.apps.running = crate::sys::process::running_apps();
            ed.v.pages.apps.listed = true;
        }
    });
    ui.add_space(4.0);
    let running = ed.v.pages.apps.running.clone();
    if running.is_empty() {
        note(ui, "No other window on screen", DIM);
    }
    for app in &running {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(app.label()).size(13.0).color(theme::TEXT));
            if !app.product.is_empty() {
                ui.label(RichText::new(&app.exe).size(11.5).color(MUTED));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let probe = app.rule(Mode::Off);
                match user_rule_for(&ed.s.rules, &probe) {
                    Some(r) => {
                        ui.label(RichText::new(format!("rule: {}", r.mode.words())).size(11.5).color(MUTED));
                    }
                    None => {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (m, l) in [(Mode::Correct, "Correct here"), (Mode::Off, "Off here")] {
                            if small_button(ui, l).clicked() {
                                ed.s.rules.insert(0, app.rule(m));
                            }
                        }
                        if let Some(d) = defaults.iter().find(|d| d.matches(&crate::apps::AppId { product: &app.product, exe: &app.exe, class: "", title: "" })) {
                            ui.label(RichText::new(format!("default: {}", if d.mode.corrects() { "correct" } else { "off" })).size(11.5).color(DIM));
                        }
                    }
                }
            });
        });
    }
    // the defaults
    ui.add_space(14.0);
    section(ui, "Defaults");
    ui.add_space(4.0);
    for kind in [RuleKind::Terminal, RuleKind::Editor, RuleKind::Game, RuleKind::PasswordManager, RuleKind::Remote, RuleKind::System, RuleKind::Chat] {
        let group: Vec<&Rule> = defaults.iter().filter(|d| d.kind == kind).collect();
        if group.is_empty() {
            continue;
        }
        let one_click = matches!(kind, RuleKind::Terminal | RuleKind::Editor);
        let open_id = egui::Id::new(("apps-kind", kind_words(kind)));
        let mut open = ui.ctx().data_mut(|d| *d.get_temp_mut_or(open_id, false));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let glyph = if open { "\u{E70D}" } else { "\u{E76C}" };
            if ui.add(egui::Button::new(RichText::new(glyph).font(theme::icons(9.0)).color(theme::TEXT2)).frame(false).min_size(vec2(18.0, 18.0))).clicked() {
                open = !open;
            }
            let r = ui.add(egui::Label::new(RichText::new(kind_words(kind)).size(12.5).color(theme::TEXT2)).sense(egui::Sense::click()));
            if r.clicked() {
                open = !open;
            }
            ui.label(RichText::new(format!("{}", group.len())).size(11.0).color(DIM));
            if one_click {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let on = kind_enabled(&ed.s.rules, &defaults, kind);
                    if small_button(ui, if on { "Turn off again" } else { "Enable all" }).clicked() {
                        enable_kind(&mut ed.s.rules, &defaults, kind, !on);
                    }
                });
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(open_id, open));
        if open {
            for d in group {
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new(d.label()).size(12.5).color(theme::TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match user_rule_for(&ed.s.rules, d) {
                        Some(r) => {
                            ui.label(RichText::new(format!("yours: {}", r.mode.words())).size(11.5).color(theme::GREEN));
                        }
                        None => {
                            if d.mode.corrects() {
                                ui.label(RichText::new("correct").size(11.5).color(MUTED));
                            } else {
                                if small_button(ui, "Enable").clicked() {
                                    ed.s.rules.insert(0, Rule { mode: Mode::Correct, kind: RuleKind::User, ..d.clone() });
                                }
                                ui.label(RichText::new("off").size(11.5).color(MUTED));
                            }
                        }
                    });
                });
            }
        }
    }
}

// ───────────────────────── World of Warcraft ─────────────────────────

/// The addon's folder name, in the repo, beside the exe and in the game.
pub const ADDON_NAME: &str = "WinAutocorrectLink";

/// Where the addon's source is: `addons\WinAutocorrectLink` beside the exe (a release), else
/// the repo's (development).
pub fn addon_source() -> Option<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = vec![];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("addons").join(ADDON_NAME));
    }
    candidates.push(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("addons").join(ADDON_NAME));
    candidates.into_iter().find(|d| d.join(format!("{ADDON_NAME}.toc")).is_file())
}

/// Where the game loads it from: `<root>\_forever_\Interface\AddOns\WinAutocorrectLink`.
pub fn addon_target(root: &std::path::Path) -> std::path::PathBuf {
    root.join("_forever_").join("Interface").join("AddOns").join(ADDON_NAME)
}

/// Copy the addon's files from `src` into `dst` (made if needed), overwriting what is there.
/// Subfolders come along, except `.git` and `tests` and anything starting with a dot. Nothing
/// outside `dst` is written. Returns the number of files copied.
pub fn copy_addon(src: &std::path::Path, dst: &std::path::Path) -> Result<usize, String> {
    if !src.join(format!("{ADDON_NAME}.toc")).is_file() {
        return Err(format!("{} holds no {ADDON_NAME}.toc", src.display()));
    }
    fn walk(src: &std::path::Path, dst: &std::path::Path, n: &mut usize) -> Result<(), String> {
        std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        for entry in std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let name_s = name.to_string_lossy();
            if name_s.starts_with('.') || name_s == "tests" {
                continue;
            }
            let from = entry.path();
            let to = dst.join(&name);
            if from.is_dir() {
                walk(&from, &to, n)?;
            } else if from.is_file() {
                std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
                *n += 1;
            }
        }
        Ok(())
    }
    let mut n = 0;
    walk(src, dst, &mut n)?;
    if n == 0 {
        return Err(format!("nothing to copy in {}", src.display()));
    }
    Ok(n)
}

/// The Apps page's World of Warcraft row: Off / Correct via link, the addon's install, and the
/// Autocorrect Forever note when the link reported it.
pub fn wow_link_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let on = crate::apps::wow_link_on(&ed.s.rules);
    if let Some(v) = theme::chips(ui, on, &[(false, "Off"), (true, "Correct via link")]) {
        crate::apps::set_wow_link(&mut ed.s.rules, v);
    }
    note(ui, "Needs the WinAutocorrect Link addon; see docs/WOW-LINK.md. Off: the hook comes out while the game is in front.", DIM);
    let root = wow_root(&ed.v.shared);
    let target = addon_target(&root);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let installed = target.join(format!("{ADDON_NAME}.toc")).is_file();
        if small_button(ui, if installed { "Reinstall the WoW addon" } else { "Install the WoW addon" }).clicked() {
            ed.v.pages.wow_link = Some(match addon_source() {
                None => ("The addon's files were not found beside WinAutocorrect.exe (addons\\WinAutocorrectLink)".to_string(), false),
                Some(src) if !root.join("_forever_").is_dir() => (format!("No _forever_ client under {} (Names & words sets the WoW folder); the addon is in {}", root.display(), src.display()), false),
                Some(src) => match copy_addon(&src, &target) {
                    Ok(n) => (format!("{n} files copied to {} · enable it in the game's AddOns list, then /reload", target.display()), true),
                    Err(e) => (e, false),
                },
            });
        }
        match &ed.v.pages.wow_link {
            Some((t, ok)) => status(ui, t.clone(), if *ok { theme::GREEN } else { theme::RED }),
            None => note(ui, if installed { format!("Installed in {}", target.display()) } else { format!("Goes to {}", target.display()) }, DIM),
        }
    });
    if ed.v.shared.status().acf_seen {
        status(ui, crate::core::ACF_NOTE, theme::TEXT2);
    }
}

// ───────────────────────── engine data ─────────────────────────

/// The data version on disk: the manifest's, else the folder that was found.
pub fn data_version() -> String {
    match crate::app::engine_dir() {
        Some(dir) => match std::fs::read_to_string(dir.join(crate::data::MANIFEST_NAME)).ok().and_then(|t| crate::data::Manifest::from_json(&t).ok()) {
            Some(m) => format!("{} · {}", m.version, dir.display()),
            None => format!("development build · {}", dir.display()),
        },
        None => "missing".to_string(),
    }
}

pub fn data_version_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let shared = ed.v.shared.clone();
    theme::mono_line(ui, &data_version());
    let p = shared.download.lock().map(|d| d.clone()).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let running = p.state == crate::sys::download::State::Running;
        let can = !running;
        if small_button_enabled(ui, can, "Download / check").on_hover_text("Fetches what is missing or different").clicked() {
            shared.send(Cmd::DownloadData);
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    });
    if let Some(words) = p.words() {
        let color = match p.state {
            crate::sys::download::State::Failed(_) => theme::RED,
            crate::sys::download::State::Done => theme::GREEN,
            _ => theme::TEXT3,
        };
        status(ui, words, color);
    }
    if p.state == crate::sys::download::State::Running {
        if p.total > 0 {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 2.0, theme::SURFACE4);
            let f = (p.done as f32 / p.total as f32).clamp(0.0, 1.0);
            ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, vec2(rect.width() * f, 4.0)), 2.0, theme::ACCENT);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }
}

// ───────────────────────── health ─────────────────────────

/// The live numbers (the Advanced page). Repaints at 2 Hz while drawn.
pub fn health_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    use std::sync::atomic::Ordering::Relaxed;
    let st = ed.v.shared.status();
    let (ws, private) = crate::sys::window::memory_mb();
    let up = ed.v.shared.started.elapsed().as_secs();
    let uptime = if up < 3600 { format!("{} min", up / 60) } else { format!("{} h {:02} min", up / 3600, (up % 3600) / 60) };
    let hook = if st.hook_installed { "installed".to_string() } else { "out".to_string() };
    let rows: Vec<(&str, String)> = vec![
        ("Hook", format!("{hook} · {} callbacks · reinstalled {} times", STATS.callbacks.load(Relaxed), STATS.hook_reinstalls.load(Relaxed))),
        ("Hook time", format!("avg {:.1} µs · max {} µs · {} over {} µs", STATS.callback_avg_us(), STATS.callback_us_max.load(Relaxed), STATS.slow.load(Relaxed), STATS.slow_threshold_us.load(Relaxed))),
        ("Queue", format!("{} now · {} at most", STATS.queue.load(Relaxed), STATS.queue_max.load(Relaxed))),
        ("Since start", format!("{} corrections · {} undone · {} retyped · {} words typed", STATS.corrections.load(Relaxed), STATS.undos.load(Relaxed), STATS.reverts_retyped.load(Relaxed), STATS.words_typed.load(Relaxed))),
        ("Correction send", format!("last {} µs · max {} µs · {} holds aborted · {} keys held", STATS.last_send_us.load(Relaxed), STATS.send_us_max.load(Relaxed), STATS.holds_aborted.load(Relaxed), STATS.held_keys.load(Relaxed))),
        ("Field check", format!("{} mismatches · {} late", STATS.verify_mismatch.load(Relaxed), STATS.verify_late.load(Relaxed))),
        ("WoW link", format!("{} ok · {} no link · {} mismatches", STATS.link_ok.load(Relaxed), STATS.link_none.load(Relaxed), STATS.link_mismatch.load(Relaxed))),
        ("Probes", format!("{} / {} answered", STATS.probes_seen.load(Relaxed), STATS.probes_sent.load(Relaxed))),
        ("Memory", format!("{ws:.0} MB working set · {private:.0} MB private")),
        ("In front", if st.app.is_empty() { "nothing known".to_string() } else { format!("{}{}", st.app, if st.app_off { " (off here)" } else { "" }) }),
        ("Uptime", uptime),
    ];
    let lw = 120.0;
    for (k, v) in rows {
        ui.horizontal(|ui| {
            ui.add_sized(vec2(lw, 18.0), egui::Label::new(RichText::new(k).size(11.5).color(theme::TEXT3)).halign(egui::Align::LEFT));
            ui.label(RichText::new(v).size(12.5).color(theme::TEXT));
        });
    }
    if let Some(p) = &st.problem {
        ui.add_space(4.0);
        status(ui, p.clone(), theme::RED);
    }
    // (live only while this page is on screen: a frame every half second, none otherwise)
    ui.ctx().request_repaint_after(Duration::from_millis(500));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(name: &str, count: u32) -> Candidate {
        Candidate { name: name.into(), count, name_like: 1 }
    }

    #[test]
    fn the_wow_import_list_keeps_nothing_until_confirmed() {
        let mut w = WowImport::new(std::path::PathBuf::from("X:\\nowhere"));
        assert!(w.confirm().is_none(), "an empty list confirms nothing");
        w.set_candidates(3, vec![cand("Veyrith", 5), cand("Dovrek", 2), cand("Whitemane", 2)]);
        assert_eq!(w.selected().len(), 3, "everything checked at first");
        w.items[1].on = false;
        assert_eq!(w.selected(), vec!["Veyrith", "Whitemane"]);
        assert_eq!(w.imported, None, "toggling saves nothing");
        w.set_all(false);
        assert!(w.confirm().is_none(), "nothing chosen: nothing to save");
        w.set_all(true);
        w.items[0].on = false;
        let (group, names) = w.confirm().expect("the chosen names");
        assert_eq!(group, WOW_GROUP);
        assert_eq!(names, vec!["Dovrek", "Whitemane"]);
        assert_eq!(w.items.len(), 1, "the unchecked name stays on the list");
        assert_eq!(w.items[0].name, "Veyrith");
        assert_eq!(w.imported, Some(2));
    }

    #[test]
    fn the_learned_filter_matches_word_source_and_group() {
        let mk = |w: &str, s: Source, g: Option<&str>| Learned { word: w.into(), forced_casing: false, source: s, count: 1, first_seen: 0, last_seen: 0, group: g.map(|g| g.to_string()) };
        let mut v = LearnedView { rows: vec![mk("Thrallmar", Source::Imported, Some("WoW")), mk("MKO", Source::Reverted, None), mk("BridgeControl", Source::ConfidentUse, None)], ..Default::default() };
        assert_eq!(v.filtered().len(), 3);
        v.filter = "wow".into();
        assert_eq!(v.filtered()[0].word, "Thrallmar");
        v.filter = "kept".into();
        assert_eq!(v.filtered()[0].word, "MKO");
        v.filter = "bridge conf".into();
        assert_eq!(v.filtered()[0].word, "BridgeControl");
        assert_eq!(v.groups(), vec![("WoW".to_string(), 1)]);
    }

    #[test]
    fn relative_times_and_source_words() {
        assert_eq!(ago(1000, 1060), "just now");
        assert_eq!(ago(0, 3600), "today");
        assert_eq!(ago(0, 90_000), "yesterday");
        assert_eq!(ago(0, 5 * 86_400 + 10), "5 days ago");
        assert_eq!(ago(0, 100 * 86_400), "3 months ago");
        assert_eq!(source_words(Source::Reverted), "kept as typed");
    }

    #[test]
    fn the_addon_copy_takes_the_files_and_subfolders_but_not_git_or_tests() {
        let base = crate::settings::data_dir().join(format!("addon-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src").join(ADDON_NAME);
        let root = base.join("wow");
        let dst = addon_target(&root);
        assert!(dst.ends_with(std::path::Path::new("_forever_").join("Interface").join("AddOns").join(ADDON_NAME)));
        // no toc: not the addon
        std::fs::create_dir_all(&src).unwrap();
        assert!(copy_addon(&src, &dst).unwrap_err().contains("toc"));
        std::fs::write(src.join(format!("{ADDON_NAME}.toc")), "## Title: x").unwrap();
        std::fs::write(src.join("Encoder.lua"), "-- e").unwrap();
        std::fs::write(src.join("WinAutocorrectLink.lua"), "-- w").unwrap();
        std::fs::write(src.join("README.md"), "# r").unwrap();
        std::fs::create_dir_all(src.join("tests")).unwrap();
        std::fs::write(src.join("tests").join("vectors.txt"), "v").unwrap();
        std::fs::create_dir_all(src.join(".git")).unwrap();
        std::fs::write(src.join(".git").join("HEAD"), "ref").unwrap();
        std::fs::create_dir_all(src.join("Libs")).unwrap();
        std::fs::write(src.join("Libs").join("lib.lua"), "-- l").unwrap();
        assert_eq!(copy_addon(&src, &dst), Ok(5));
        assert!(dst.join("Encoder.lua").is_file() && dst.join("Libs").join("lib.lua").is_file() && dst.join("README.md").is_file());
        assert!(!dst.join("tests").exists() && !dst.join(".git").exists());
        // a second copy overwrites
        std::fs::write(src.join("Encoder.lua"), "-- e2").unwrap();
        assert_eq!(copy_addon(&src, &dst), Ok(5));
        assert_eq!(std::fs::read_to_string(dst.join("Encoder.lua")).unwrap(), "-- e2");
        // nothing written outside the target
        let addons = dst.parent().unwrap();
        assert_eq!(std::fs::read_dir(addons).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&base);
        // the repo's addon is found in development
        if let Some(s) = addon_source() {
            assert!(s.join(format!("{ADDON_NAME}.toc")).is_file());
        }
    }

    #[test]
    fn one_click_enables_every_terminal_and_one_more_click_undoes_it() {
        let defaults = crate::apps::defaults();
        let mut rules = vec![Rule::exe("notepad.exe", Mode::Off, RuleKind::User)];
        assert!(!kind_enabled(&rules, &defaults, RuleKind::Terminal));
        enable_kind(&mut rules, &defaults, RuleKind::Terminal, true);
        assert!(kind_enabled(&rules, &defaults, RuleKind::Terminal));
        let n_term = defaults.iter().filter(|d| d.kind == RuleKind::Terminal).count();
        assert_eq!(rules.len(), 1 + n_term);
        let cmd = crate::apps::resolve(&rules, &defaults, &crate::apps::AppId { product: "", exe: "cmd.exe", class: "", title: "" });
        assert_eq!(cmd.mode, Mode::Correct, "the user rule wins over the default");
        enable_kind(&mut rules, &defaults, RuleKind::Terminal, false);
        assert_eq!(rules.len(), 1, "the notepad rule stays");
        assert!(user_rule_for(&rules, &Rule::exe("NOTEPAD.EXE", Mode::Off, RuleKind::User)).is_some(), "exe names compare case-insensitively");
        assert!(user_rule_for(&rules, &Rule::product("Notepad", Mode::Off, RuleKind::User)).is_none());
    }
}
