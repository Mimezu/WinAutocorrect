//! The settings window (Mosaic's `ui/settings.rs`, trimmed to a top-level window; 05 §1.1): a
//! sidebar of pages with a search over every option, cards per group, one row per option (name
//! and one line of what it does on the left, its control on the right), a dot on every option
//! that isn't at its default (click: reset), "Reset section", "Reset all settings…", and the
//! version. Changes apply and save as they are made: there is no OK button. Each frame clones
//! the settings, draws, diffs, writes back, saves and tells the engine thread.
//!
//! An option is one entry of `ROWS`: its page, group, words, control and how it resets. Adding
//! an option is adding a row; the search, the dots and the resets pick it up from there. The
//! controls that are not a plain option (word lists, the WoW import, the rules table, health,
//! the data download) live in `pages.rs`.
//! Pure parts (tested): the resets, the search, the pages' rows and labels.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, FontId, Id, Key, Layout, Margin, Modifiers, Rect, RichText, Sense, Stroke, TextEdit, UiBuilder, Vec2, pos2, vec2};

use super::pages;
use super::theme::{self, ACCENT, CARD, DIM, MUTED, chips, field, icon, note, small_button, status, switch_row};
use super::toasts::Toasts;
use crate::core::{Cmd, Forget, Shared};
use crate::settings::{CycleKeys, EnglishVariant, Settings, TakeKey, TrayClick};

/// The window's categories, in the sidebar's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    General,
    Correction,
    Suggestions,
    Languages,
    Words,
    Apps,
    Shortcuts,
    Privacy,
    Advanced,
}

impl Page {
    pub const ALL: [Page; 9] = [Page::General, Page::Correction, Page::Suggestions, Page::Languages, Page::Words, Page::Apps, Page::Shortcuts, Page::Privacy, Page::Advanced];

    pub fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Correction => "Correction",
            Page::Suggestions => "Suggestions",
            Page::Languages => "Languages",
            Page::Words => "Names & words",
            Page::Apps => "Apps",
            Page::Shortcuts => "Shortcuts",
            Page::Privacy => "Privacy & data",
            Page::Advanced => "Advanced",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Page::General => "On and off, startup, the tray icon",
            Page::Correction => "What gets corrected, and how carefully",
            Page::Suggestions => "The word bubble under the caret, and its keys",
            Page::Languages => "English, French and the keyboard",
            Page::Words => "Your words, what was learned, the WoW import",
            Page::Apps => "Where it corrects and where it stays out",
            Page::Shortcuts => "Keys that work everywhere",
            Page::Privacy => "What is kept, where, and the engine data",
            Page::Advanced => "Live health, the hook, the log",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Page::General => icon::SETTINGS,
            Page::Correction => icon::EDIT,
            Page::Suggestions => icon::BULB,
            Page::Languages => icon::GLOBE,
            Page::Words => icon::DICTIONARY,
            Page::Apps => icon::APPS,
            Page::Shortcuts => icon::KEYBOARD,
            Page::Privacy => icon::SHIELD,
            Page::Advanced => icon::MORE,
        }
    }

    /// Its name in flags and scripts.
    pub fn word(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Correction => "correction",
            Page::Suggestions => "suggestions",
            Page::Languages => "languages",
            Page::Words => "words",
            Page::Apps => "apps",
            Page::Shortcuts => "shortcuts",
            Page::Privacy => "privacy",
            Page::Advanced => "advanced",
        }
    }

    pub fn from_word(w: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.word() == w)
    }

    fn rows(self) -> impl Iterator<Item = &'static Row> {
        ROWS.iter().filter(move |r| r.page == self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// the control on the right of the label (under it when the window is narrow)
    Inline,
    /// the control under the label, full width (paths, lists)
    Wide,
    /// the control draws the whole row (lists, tables, health)
    Whole,
}

/// One option: where it is, what it's called and does, its control, and how it resets.
pub struct Row {
    pub page: Page,
    /// rows of a page with the same group share a card
    pub group: &'static str,
    pub label: &'static str,
    pub what: &'static str,
    /// more words the search finds it by
    pub also: &'static str,
    pub kind: Kind,
    /// back to the default (`d`); None: not an option (lists, health, buttons)
    pub reset: Option<fn(&mut Settings, &Settings)>,
    pub ctl: fn(&mut Ed, &mut egui::Ui),
}

impl Row {
    const fn new(page: Page, group: &'static str, label: &'static str, what: &'static str, ctl: fn(&mut Ed, &mut egui::Ui)) -> Row {
        Row { page, group, label, what, also: "", kind: Kind::Inline, reset: None, ctl }
    }
    const fn wide(self) -> Row {
        Row { kind: Kind::Wide, ..self }
    }
    const fn whole(self) -> Row {
        Row { kind: Kind::Whole, ..self }
    }
    const fn also(self, also: &'static str) -> Row {
        Row { also, ..self }
    }
    const fn resets(self, f: fn(&mut Settings, &Settings)) -> Row {
        Row { reset: Some(f), ..self }
    }

    /// Changed from its default.
    pub fn modified(&self, s: &Settings) -> bool {
        self.reset.is_some_and(|f| {
            let mut t = s.clone();
            f(&mut t, defaults());
            t != *s
        })
    }

    /// Found by every word of `q` (in its label, description, group, page or extra words).
    pub fn matches(&self, q: &str) -> bool {
        let hay = format!("{} {} {} {} {}", self.label, self.what, self.also, self.group, self.page.title()).to_lowercase();
        q.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
    }
}

fn defaults() -> &'static Settings {
    static D: std::sync::OnceLock<Settings> = std::sync::OnceLock::new();
    D.get_or_init(Settings::default)
}

use Page as P;

// Wording (05 §1.1): a label is a few words and does the work; a description only where the
// label can't, and then one short sentence. No explanations of how the feature works.
#[rustfmt::skip]
pub const ROWS: &[Row] = &[
    Row::new(P::General, "Correction", "Correct as I type", "", enabled_ctl).also("on off enabled toggle pause").resets(|s, d| s.enabled = d.enabled),
    Row::new(P::General, "Correction", "Pause", "", pause_ctl).also("resume minutes hour tomorrow"),
    Row::new(P::General, "Startup", "Start with Windows", "Hidden, in the tray", autostart_ctl).also("login boot run key").resets(|s, d| s.start_with_windows = d.start_with_windows),
    Row::new(P::General, "Tray icon", "Left click", "", tray_click_ctl).also("tray icon click toggle pause settings").resets(|s, d| s.tray_click = d.tray_click),

    Row::new(P::Correction, "What is corrected", "Strength", "Careful leaves more typos; Bold fixes more and may touch a new name", strength_ctl).also("bold aggressive careful cautious balanced level confidence").resets(|s, d| s.strength = d.strength),
    Row::new(P::Correction, "What is corrected", "Sentence check", "Rereads the last words once the next ones are typed: their / there, it start / starts", sentence_check_ctl).also("grammar context model llm second look agreement that than your you're").resets(|s, d| s.sentence_check = d.sentence_check),
    Row::new(P::Correction, "What is corrected", "Sentence check in French", "a / à, -er / -é: less sure than in English", sentence_french_ctl).also("français grammaire accord homophone").resets(|s, d| s.sentence_french = d.sentence_french),
    Row::new(P::Correction, "What is corrected", "Typos", "", typos_ctl).also("spelling mistakes").resets(|s, d| s.typos = d.typos),
    Row::new(P::Correction, "What is corrected", "Accents", "é, ç, à: added when missing", accents_ctl).also("diacritics french").resets(|s, d| s.accents = d.accents),
    Row::new(P::Correction, "What is corrected", "Capitals", "Names and casings you use", capitals_ctl).also("uppercase proper names casing").resets(|s, d| s.capitals = d.capitals),
    Row::new(P::Correction, "What is corrected", "Sentence capitals", "After . ! ? and at the start", sentence_ctl).also("uppercase first letter").resets(|s, d| s.sentence_capitals = d.sentence_capitals),
    Row::new(P::Correction, "What is corrected", "Accents across languages", "An English word typed in a French sentence keeps its accents", cross_ctl).also("mixed bilingual").resets(|s, d| s.cross_language_accents = d.cross_language_accents),
    Row::new(P::Correction, "Learning", "Reverts before a word is left alone", "Backspace right after a correction is a revert", reverts_ctl).also("undo learn keep as typed count").resets(|s, d| s.reverts_to_learn = d.reverts_to_learn),
    Row::new(P::Correction, "Safety", "Check the field before correcting", "Through UI Automation, where the app allows it", verify_ctl).also("uia verify tier safe").resets(|s, d| s.uia_verify = d.uia_verify),

    Row::new(P::Suggestions, "The bubble", "Suggestions while typing", "The end of the word in a bubble under the caret; keep typing to ignore it", suggest_ctl).also("prediction completion autocomplete bubble tab next word predict").resets(|s, d| s.suggest = d.suggest),
    Row::new(P::Suggestions, "The bubble", "Next word", "After a space, from the phrases you type often, in each app", suggest_next_ctl).also("prediction next word phrases predict").resets(|s, d| s.suggest_next = d.suggest_next),
    Row::new(P::Suggestions, "Keys", "Take the word", "→ suits apps where Tab moves to the next field", suggest_take_ctl).also("accept tab right arrow shortcut key complete").resets(|s, d| s.suggest_take = d.suggest_take),
    Row::new(P::Suggestions, "Keys", "Choose another word", "Shift+Tab goes to the next one; the arrows go both ways", suggest_cycle_ctl).also("cycle next previous shift tab arrows up down left right shortcut key highlight").resets(|s, d| s.suggest_cycle = d.suggest_cycle),
    Row::new(P::Suggestions, "Keys", "Hide it", "A tap of Ctrl, or just keep typing; it goes by itself after 4 s", nothing_ctl).also("dismiss close escape ctrl ignore"),
    Row::new(P::Suggestions, "Keys", "Only right after a key", "The keys act on the bubble only while it is up for the key just typed; at any other time they reach the app as usual", nothing_ctl).also("safe conflict shortcut other apps"),

    Row::new(P::Languages, "English", "English variant", "", english_ctl).also("canadian us uk british american spelling colour color").resets(|s, d| s.english = d.english),
    Row::new(P::Languages, "French", "French", "", french_ctl).also("français").resets(|s, d| s.french = d.french),
    Row::new(P::Languages, "Keyboard", "Layout", "Which keys are neighbours, for typo guesses", layout_ctl).also("us international azerty qwerty dead keys").resets(|s, d| s.layout_hint = d.layout_hint.clone()),

    Row::new(P::Words, "Your words", "words.txt", "word · Word! (always this casing) · typed => intended", pages::words_ctl).whole().also("list dictionary never correct rule replace casing edit"),
    Row::new(P::Words, "Learned", "Learned words", "", pages::learned_ctl).whole().also("reverted confident imported delete forget source count last seen search"),
    Row::new(P::Words, "Import", "WoW character names", "From the game's saved variables, read only; nothing is saved until you confirm", pages::wow_ctl).whole().also("world of warcraft import names realm guild scan"),

    Row::new(P::Apps, "Games", "World of Warcraft", "Chat only, while the WinAutocorrect Link addon shows that a chat box has the keyboard", pages::wow_link_ctl).whole().also("wow game link addon install correct via link chat"),
    Row::new(P::Apps, "Rules", "Per-app rules", "Yours first, then the defaults; first match wins", pages::rules_ctl).whole().also("off correct game terminal editor password remote add running window exe product enable"),

    Row::new(P::Shortcuts, "Everywhere", "Turn on or off", "", hotkey_toggle_ctl).also("hotkey global toggle key").resets(|s, d| s.hotkey_toggle = d.hotkey_toggle.clone()),
    Row::new(P::Shortcuts, "Everywhere", "Translate the sentence", "Arrives in M4", hotkey_translate_ctl).also("hotkey global translate french english"),
    Row::new(P::Shortcuts, "This window", "In this window", "", window_keys_ctl).wide().also("navigate search close escape"),

    Row::new(P::Privacy, "Learning", "Incognito", "Still corrects; learns and keeps nothing", incognito_ctl).also("private general nothing remembered").resets(|s, d| s.incognito = d.incognito),
    Row::new(P::Privacy, "Learning", "Forget everything learned", "Your words.txt stays", forget_ctl).also("delete reset learned clear"),
    Row::new(P::Privacy, "Learning", "Export learned words", "A plain text file in the data folder", export_ctl).also("save backup text"),
    Row::new(P::Privacy, "Files", "Data folder", "Settings, your lists, the learned words (encrypted), the log", folder_ctl).wide().also("where location explorer open appdata"),
    Row::new(P::Privacy, "Engine data", "Data on disk", "", pages::data_version_ctl).wide().also("version lexicon manifest download check update"),
    Row::new(P::Privacy, "Engine data", "Download automatically", "When the data is missing at start", auto_download_ctl).also("fresh install first run fetch").resets(|s, d| s.auto_download_data = d.auto_download_data),
    Row::new(P::Privacy, "Engine data", "Update automatically", "New versions install themselves when you are away from the keyboard (checked every 6 hours; the tray menu checks now)", auto_update_ctl).also("update upgrade new version release latest").resets(|s, d| s.auto_update = d.auto_update),
    Row::new(P::Privacy, "Engine data", "Download address", "A release's download folder", data_url_ctl).wide().also("url server github").resets(|s, d| s.data_url = d.data_url.clone()),

    Row::new(P::Advanced, "Health", "Live", "", pages::health_ctl).whole().also("hook time average max queue depth corrections undos memory stats"),
    Row::new(P::Advanced, "The hook", "Turn off when the hook is slow", "Over this for a minute: the app turns itself off and says so", auto_off_ctl).also("threshold p99 microseconds lag").resets(|s, d| s.auto_off_us = d.auto_off_us),
    Row::new(P::Advanced, "The hook", "Hold keys at most", "Keys typed during a correction wait this long", hold_ctl).also("abort milliseconds replay").resets(|s, d| s.hold_abort_ms = d.hold_abort_ms),
    Row::new(P::Advanced, "Log", "Verbose log", "Timings of every decision; never the text", verbose_ctl).also("debug diagnostics").resets(|s, d| s.verbose_log = d.verbose_log),
    Row::new(P::Advanced, "Log", "Log file", "", log_ctl).wide().also("open diagnostics file"),
];

// ───────────────────────── the window's state ─────────────────────────

/// What a reset or a deletion waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// a page, or None for all
    Reset(Option<Page>),
    ForgetAll,
    ForgetGroup(String),
}

/// The settings window between frames.
pub struct View {
    pub shared: Arc<Shared>,
    pub page: Page,
    pub search: String,
    pub confirm: Option<Confirm>,
    /// the sidebar's page with the keyboard focus
    focused: Option<Page>,
    /// the toggle shortcut is being recorded
    pub recording: bool,
    pub toasts: Toasts,
    pub pages: pages::State,
    /// a control closes the window
    pub close: bool,
    /// the window got the focus since the last frame: hand-edited files are re-read
    pub focus_gained: bool,
    /// drawn at least once (the key that opened it doesn't close it again)
    shown: bool,
}

impl View {
    pub fn new(shared: Arc<Shared>, page: Option<Page>) -> View {
        let mut v = View { shared: shared.clone(), page: page.unwrap_or_default(), search: String::new(), confirm: None, focused: None, recording: false, toasts: Toasts::default(), pages: pages::State::new(&shared), close: false, focus_gained: true, shown: false };
        // the first-run offer: once, when the WoW folder is there
        let offered = shared.settings.lock().map(|s| s.wow_import_offered).unwrap_or(true);
        if !offered && pages::wow_root(&shared).join("_forever_").is_dir() {
            v.toasts.offer("Import your WoW character names so they are never corrected?", "Import");
            if let Ok(mut s) = shared.settings.lock() {
                s.wow_import_offered = true;
                s.save();
            }
        }
        v
    }

    pub fn toast(&mut self, text: impl Into<String>, ok: bool) {
        self.toasts.push(text, ok);
    }
}

/// What a row's control works on: the frame's copy of the settings and the window.
pub struct Ed<'a> {
    pub s: &'a mut Settings,
    pub v: &'a mut View,
}

// ───────────────────────── look ─────────────────────────

const SIDEBAR: f32 = 220.0;

/// The search hits' background.
fn hit_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(ACCENT.r(), ACCENT.g(), ACCENT.b(), 110)
}

/// `text` with the words of `q` marked (the search's hits).
pub fn marked(text: &str, q: &str, font: FontId, color: Color32, mark: Color32) -> LayoutJob {
    // ASCII lowercase keeps byte offsets: hits index `text` directly
    let lower = text.to_ascii_lowercase();
    let mut hit = vec![false; text.len()];
    for w in q.split_whitespace().map(|w| w.to_ascii_lowercase()) {
        let mut from = 0;
        while let Some(i) = lower[from..].find(&w) {
            hit[from + i..from + i + w.len()].fill(true);
            from += i + w.len();
        }
    }
    let mut job = LayoutJob::default();
    let mut push = |s: &str, on: bool| {
        if !s.is_empty() {
            job.append(s, 0.0, TextFormat { font_id: font.clone(), color: if on { theme::TEXT } else { color }, background: if on { mark } else { Color32::TRANSPARENT }, ..Default::default() });
        }
    };
    let (mut run, mut on) = (String::new(), false);
    for (i, c) in text.char_indices() {
        if hit[i] != on {
            push(&run, on);
            run.clear();
            on = hit[i];
        }
        run.push(c);
    }
    push(&run, on);
    job
}

// ───────────────────────── the controls ─────────────────────────

fn enabled_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let st = ed.v.shared.status();
    switch_row(ui, &mut ed.s.enabled);
    if let Some(p) = &st.problem {
        status(ui, format!("Problem: {p}"), theme::RED);
        if st.data_missing {
            note(ui, "Privacy & data › Engine data has the download.", MUTED);
        }
    } else if st.on && !ed.s.enabled {
        // (the switch was just turned off this frame: nothing to say yet)
    } else if !st.app.is_empty() {
        status(ui, format!("In front: {}{}", st.app, if st.app_off { " (off here)" } else { "" }), if st.app_off { theme::TEXT3 } else { theme::GREEN });
    }
}

fn pause_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let st = ed.v.shared.status();
    let shared = ed.v.shared.clone();
    theme::right(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if st.paused() {
            if small_button(ui, "Resume").clicked() {
                shared.send(Cmd::Resume);
            }
        } else {
            ui.add_enabled_ui(st.on, |ui| {
                for (ms, l) in [(0u64, "Until tomorrow"), (60 * 60_000, "1 hour"), (15 * 60_000, "15 min")] {
                    if small_button(ui, l).clicked() {
                        shared.send(Cmd::Pause(if ms == 0 { crate::tray::until_tomorrow_ms() } else { ms }));
                    }
                }
            });
        }
    });
    if st.paused() {
        status(ui, st.words(), theme::TEXT3);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
    }
}

fn autostart_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.start_with_windows);
}

fn tray_click_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    if let Some(v) = chips(ui, ed.s.tray_click, &[(TrayClick::Toggle, "Turn on / off"), (TrayClick::Pause, "Pause 1 hour"), (TrayClick::Settings, "Settings")]) {
        ed.s.tray_click = v;
    }
}

fn typos_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.typos);
}
fn accents_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.accents);
}
fn capitals_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.capitals);
}
fn sentence_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.sentence_capitals);
}
fn cross_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let on = ed.s.accents;
    ui.add_enabled_ui(on, |ui| switch_row(ui, &mut ed.s.cross_language_accents));
}

fn reverts_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let cur = ed.s.reverts();
    if let Some(v) = chips(ui, cur, &[(1u32, "1"), (2, "2"), (3, "3"), (4, "4"), (5, "5")]) {
        ed.s.reverts_to_learn = v;
    }
}

fn verify_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.uia_verify);
}

const LATER: &str = "Takes effect in a later version";

fn strength_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let on = ed.s.typos;
    ui.add_enabled_ui(on, |ui| {
        if let Some(v) = chips(ui, ed.s.strength, &[(engine::Strength::Careful, "Careful"), (engine::Strength::Balanced, "Balanced"), (engine::Strength::Bold, "Bold")]) {
            ed.s.strength = v;
        }
    });
}

fn sentence_check_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let on = ed.s.typos;
    ui.add_enabled_ui(on, |ui| switch_row(ui, &mut ed.s.sentence_check));
    if !crate::second_look::model_installed() {
        note(ui, "The sentence model is not installed yet: it downloads by itself (about 620 MB), or from the tray's Download data…", DIM);
    }
}

fn suggest_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.suggest);
}

fn suggest_take_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let on = ed.s.suggest;
    ui.add_enabled_ui(on, |ui| {
        if let Some(v) = chips(ui, ed.s.suggest_take, &[(TakeKey::Tab, "Tab"), (TakeKey::Right, "→"), (TakeKey::TabOrRight, "Tab or →")]) {
            ed.s.suggest_take = v;
        }
    });
}

fn suggest_cycle_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let on = ed.s.suggest;
    ui.add_enabled_ui(on, |ui| {
        if let Some(v) = chips(ui, ed.s.suggest_cycle, &[(CycleKeys::ShiftTab, "Shift+Tab"), (CycleKeys::ShiftLeftRight, "Shift+← →"), (CycleKeys::ShiftUpDown, "Shift+↑ ↓"), (CycleKeys::Off, "Off")]) {
            ed.s.suggest_cycle = v;
        }
    });
}

/// A row that only says something.
fn nothing_ctl(_: &mut Ed, _: &mut egui::Ui) {}

fn suggest_next_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let on = ed.s.suggest;
    ui.add_enabled_ui(on, |ui| switch_row(ui, &mut ed.s.suggest_next));
}

fn sentence_french_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let on = ed.s.typos && ed.s.sentence_check;
    ui.add_enabled_ui(on, |ui| switch_row(ui, &mut ed.s.sentence_french));
}

fn english_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    if let Some(v) = chips(ui, ed.s.english, &[(EnglishVariant::Canadian, "Canadian"), (EnglishVariant::Us, "US"), (EnglishVariant::Uk, "UK")]) {
        ed.s.english = v;
    }
    note(ui, LATER, DIM);
}

fn french_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.french);
    note(ui, LATER, DIM);
}

fn layout_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let cur = ed.s.layout_hint.as_str();
    let cur = if ["us", "us-intl", "azerty"].contains(&cur) { cur } else { "" };
    if let Some(v) = chips(ui, cur, &[("", "From the active layout"), ("us", "US"), ("us-intl", "US-International"), ("azerty", "AZERTY")]) {
        ed.s.layout_hint = v.to_string();
    }
    note(ui, LATER, DIM);
}

/// A global shortcut: a button that shows it, and listens for a new one when clicked.
fn hotkey_toggle_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let cur = ed.s.hotkey_toggle.clone();
    let capturing = ed.v.recording;
    let text = if capturing { "Press shortcut…".to_string() } else if cur.is_empty() { "None".to_string() } else { cur };
    theme::right(ui, |ui| {
        if ui.add(egui::Button::new(RichText::new(text).monospace().size(12.0).color(theme::TEXT)).selected(capturing).min_size(vec2(150.0, 24.0))).clicked() {
            ed.v.recording = !capturing;
        }
    });
    if capturing {
        note(ui, "Esc cancels · Delete clears", DIM);
    } else if let Some(e) = crate::sys::hotkey::error(crate::sys::hotkey::ID_TOGGLE).or_else(|| ed.v.shared.status().hotkey_error) {
        status(ui, e, theme::RED);
    }
}

fn hotkey_translate_ctl(_ed: &mut Ed, ui: &mut egui::Ui) {
    theme::right(ui, |ui| {
        ui.add_enabled(false, egui::Button::new(RichText::new("Ctrl+Shift+Alt+G").monospace().size(12.0).color(theme::TEXT3)).min_size(vec2(150.0, 24.0)));
    });
}

fn window_keys_ctl(_ed: &mut Ed, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        for (key, what) in [("Ctrl+F", "Search"), ("↑ ↓", "Pages"), ("Tab", "Next option"), ("Esc", "Close")] {
            theme::keycap(ui, key);
            ui.label(RichText::new(what).size(12.0).color(theme::TEXT2));
            ui.add_space(12.0);
        }
    });
}

fn incognito_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.incognito);
}

fn forget_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    theme::right(ui, |ui| {
        if small_button(ui, "Forget…").clicked() {
            ed.v.confirm = Some(Confirm::ForgetAll);
        }
    });
}

fn export_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    theme::right(ui, |ui| {
        if small_button(ui, "Export").clicked() {
            let path = crate::settings::data_dir().join("learned-words.txt");
            let (tx, rx) = std::sync::mpsc::channel();
            ed.v.shared.send(Cmd::ExportLearned(path.clone(), tx));
            match rx.recv_timeout(std::time::Duration::from_secs(2)) {
                Ok(Ok(n)) => {
                    ed.v.pages.export = Some((format!("{n} words in {}", path.display()), true));
                    crate::sys::window::reveal_path(&path);
                }
                Ok(Err(e)) => ed.v.pages.export = Some((e, false)),
                Err(_) => ed.v.pages.export = Some(("The engine did not answer".into(), false)),
            }
        }
    });
    if let Some((text, ok)) = ed.v.pages.export.clone() {
        status(ui, text, if ok { theme::GREEN } else { theme::RED });
    }
}

fn folder_ctl(_ed: &mut Ed, ui: &mut egui::Ui) {
    let dir = crate::settings::data_dir();
    theme::mono_line(ui, &dir.display().to_string());
    ui.horizontal(|ui| {
        if small_button(ui, "Open folder").clicked() {
            crate::sys::window::open_path(&dir);
        }
    });
}

fn auto_download_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.auto_download_data);
}

fn auto_update_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.auto_update);
    note(ui, concat!("This is version ", env!("CARGO_PKG_VERSION")), DIM);
}

fn data_url_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    field(ui, &mut ed.s.data_url, "Empty: the project's release (github.com/Mimezu/WinAutocorrect)");
}

fn auto_off_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let cur = ed.s.auto_off_us;
    if let Some(v) = chips(ui, cur, &[(500u32, "0.5 ms"), (1000, "1 ms"), (2000, "2 ms"), (5000, "5 ms")]) {
        ed.s.auto_off_us = v;
    }
}

fn hold_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    let cur = ed.s.hold_abort_ms;
    if let Some(v) = chips(ui, cur, &[(20u32, "20 ms"), (40, "40 ms"), (80, "80 ms"), (150, "150 ms")]) {
        ed.s.hold_abort_ms = v;
    }
}

fn verbose_ctl(ed: &mut Ed, ui: &mut egui::Ui) {
    switch_row(ui, &mut ed.s.verbose_log);
}

fn log_ctl(_ed: &mut Ed, ui: &mut egui::Ui) {
    let p = crate::log::path();
    theme::mono_line(ui, &p.display().to_string());
    ui.horizontal(|ui| {
        if small_button(ui, "Open log").clicked() {
            crate::sys::window::open_path(&p);
        }
    });
}

// ───────────────────────── drawing ─────────────────────────

/// One row: label and description on the left, the control on the right (or under them when
/// the row is wide or the window narrow). A changed option gets a dot that resets it.
fn draw_row(ed: &mut Ed, ui: &mut egui::Ui, row: &Row) {
    let q = ed.v.search.clone();
    let w = ui.available_width();
    let top = ui.cursor().min;
    let stack = row.kind != Kind::Inline || w < 500.0;
    let cw = if stack { w } else { (w * 0.42).clamp(210.0, 340.0) };
    let tw = if stack { w } else { w - cw - 28.0 };
    let mut t = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(top, vec2(tw, 10_000.0))).layout(Layout::top_down(Align::Min)));
    t.spacing_mut().item_spacing.y = 3.0;
    let label = t.add(egui::Label::new(marked(row.label, &q, FontId::proportional(13.5), theme::TEXT, hit_bg())).wrap());
    // a row says more only when it adds something to its label
    if !row.what.is_empty() {
        t.add(egui::Label::new(marked(row.what, &q, FontId::proportional(12.0), MUTED, hit_bg())).wrap());
    }
    let text = t.min_rect();
    // the control centred on the text (one line high), or under it
    let ctl_top = if stack { pos2(top.x, text.max.y + 10.0) } else { pos2(top.x + tw + 28.0, top.y + ((text.height() - ui.spacing().interact_size.y) / 2.0).clamp(0.0, 8.0)) };
    let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(ctl_top, vec2(cw, 10_000.0))).layout(Layout::top_down(Align::Min)).id_salt(row.label));
    c.spacing_mut().item_spacing.y = 6.0;
    (row.ctl)(ed, &mut c);
    let bottom = text.max.y.max(c.min_rect().max.y);
    ui.allocate_rect(Rect::from_min_max(top, pos2(top.x + w, bottom)), Sense::hover());
    if row.modified(ed.s) {
        let dot = Rect::from_center_size(pos2(top.x - 10.0, label.rect.center().y), vec2(12.0, 12.0));
        let r = ui.interact(dot, Id::new(("settings-reset-row", row.label)), Sense::click());
        ui.painter().circle_filled(dot.center(), if r.hovered() { 4.0 } else { 3.0 }, ACCENT);
        if r.on_hover_text("Reset").clicked()
            && let Some(f) = row.reset
        {
            f(ed.s, defaults());
        }
    }
}

/// Rows grouped in cards under their group's title (in a search, "Page › group", which opens
/// the page).
fn draw_rows(ed: &mut Ed, ui: &mut egui::Ui, rows: &[&'static Row], searching: bool) {
    let mut i = 0;
    while i < rows.len() {
        let (page, group) = (rows[i].page, rows[i].group);
        let n = rows[i..].iter().take_while(|r| r.page == page && r.group == group).count();
        if i > 0 {
            ui.add_space(22.0);
        }
        let title = if searching { format!("{}  ›  {}", page.title(), group) } else { group.to_string() };
        let r = ui.add(egui::Label::new(RichText::new(title.to_uppercase()).font(theme::semibold(10.5)).color(DIM).extra_letter_spacing(0.8)).sense(if searching { Sense::click() } else { Sense::hover() }));
        if searching && r.on_hover_text(format!("Open {}", page.title())).clicked() {
            ed.v.page = page;
            ed.v.search.clear();
        }
        ui.add_space(6.0);
        egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, theme::BORDER2)).corner_radius(8).inner_margin(Margin::symmetric(20, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (k, row) in rows[i..i + n].iter().enumerate() {
                if k > 0 {
                    ui.add_space(12.0);
                    let y = ui.cursor().min.y;
                    let x = ui.max_rect().x_range();
                    ui.painter().hline(x.min - 20.0..=x.max + 20.0, y, Stroke::new(1.0, theme::BORDER));
                    ui.add_space(13.0);
                }
                draw_row(ed, ui, row);
            }
        });
        i += n;
    }
}

fn sidebar_id(p: Page) -> Id {
    Id::new(("settings-page", p.word()))
}

fn search_id() -> Id {
    Id::new("settings-search")
}

fn sidebar(ed: &mut Ed, ui: &mut egui::Ui) {
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label(RichText::new("Settings").font(theme::semibold(17.0)).color(theme::TEXT));
    });
    ui.add_space(12.0);
    // the search box: an icon, the field, a clear button
    let searching = !ed.v.search.trim().is_empty();
    egui::Frame::new().fill(theme::SURFACE3).stroke(Stroke::new(1.0, if ui.memory(|m| m.has_focus(search_id())) { ACCENT } else { theme::BORDER2 })).corner_radius(6).inner_margin(Margin { left: 9, right: 6, top: 4, bottom: 4 }).outer_margin(Margin::symmetric(12, 0)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(icon::SEARCH).font(theme::icons(12.0)).color(theme::TEXT3));
            let clear_w = if searching { 20.0 } else { 0.0 };
            ui.add(TextEdit::singleline(&mut ed.v.search).id(search_id()).frame(egui::Frame::NONE).hint_text(RichText::new("Search  (Ctrl+F)").color(theme::TEXT3)).desired_width(ui.available_width() - clear_w));
            if searching && ui.add(egui::Button::new(RichText::new(icon::CLOSE).font(theme::icons(9.0)).color(theme::TEXT2)).frame(false)).on_hover_text("Clear").clicked() {
                ed.v.search.clear();
            }
        });
    });
    ui.add_space(12.0);
    let q = ed.v.search.trim().to_string();
    // the focus moved from page to page (arrows, Tab): the page follows it
    let focused = Page::ALL.into_iter().find(|p| ui.memory(|m| m.has_focus(sidebar_id(*p))));
    if let (Some(now), Some(was)) = (focused, ed.v.focused)
        && now != was
    {
        ed.v.page = now;
        ed.v.search.clear();
    }
    ed.v.focused = focused;
    for p in Page::ALL {
        let hits = if searching { p.rows().filter(|r| r.matches(&q)).count() } else { 0 };
        let selected = !searching && p == ed.v.page;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        let rect = rect.shrink2(vec2(10.0, 1.0));
        let r = ui.interact(rect, sidebar_id(p), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, p.title()));
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 6.0, theme::accent_lo(ACCENT).gamma_multiply(1.6));
            painter.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, rect.height() - 16.0)), 1.5, ACCENT);
        } else if r.hovered() {
            painter.rect_filled(rect, 6.0, theme::SURFACE3);
        }
        if r.has_focus() {
            painter.rect_stroke(rect, 6.0, Stroke::new(1.0, ACCENT.lerp_to_gamma(Color32::WHITE, 0.3)), egui::StrokeKind::Inside);
        }
        let dim = searching && hits == 0;
        let color = if selected { theme::TEXT } else if dim { theme::TEXT3 } else { theme::TEXT2 };
        painter.text(pos2(rect.left() + 14.0, rect.center().y), egui::Align2::LEFT_CENTER, p.icon(), theme::icons(14.0), if selected { ACCENT.lerp_to_gamma(Color32::WHITE, 0.35) } else { color });
        painter.text(pos2(rect.left() + 40.0, rect.center().y), egui::Align2::LEFT_CENTER, p.title(), if selected { theme::semibold(13.0) } else { FontId::proportional(13.0) }, color);
        if hits > 0 {
            painter.text(pos2(rect.right() - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, hits.to_string(), FontId::proportional(11.5), ACCENT.lerp_to_gamma(Color32::WHITE, 0.35));
        }
        if r.clicked() {
            ed.v.page = p;
            ed.v.search.clear();
        }
    }
    // the bottom: reset all, the reassurance that nothing needs saving, and which build this is
    let rest = ui.available_rect_before_wrap();
    let mut b = ui.new_child(UiBuilder::new().max_rect(rest.shrink2(vec2(18.0, 16.0))).layout(Layout::bottom_up(Align::Min)));
    b.spacing_mut().item_spacing.y = 8.0;
    b.label(RichText::new(format!("{} {}", crate::settings::APP_NAME, env!("CARGO_PKG_VERSION"))).size(10.5).color(DIM));
    b.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new(icon::CHECK).font(theme::icons(10.0)).color(theme::GREEN));
        ui.label(RichText::new("Changes are saved automatically").size(11.0).color(DIM));
    });
    if b.add(egui::Button::new(RichText::new("Reset all settings…").size(12.0).color(theme::TEXT2)).frame(false)).clicked() {
        ed.v.confirm = Some(Confirm::Reset(None));
    }
}

/// The right side: the page's title, then its rows (or the search's).
fn content(ed: &mut Ed, ui: &mut egui::Ui, before: &Settings) {
    let q = ed.v.search.trim().to_string();
    let searching = !q.is_empty();
    let rows: Vec<&'static Row> = if searching { ROWS.iter().filter(|r| r.matches(&q)).collect() } else { ed.v.page.rows().collect() };
    let full = ui.max_rect();
    // the header
    let header = Rect::from_min_size(full.min, vec2(full.width(), 78.0));
    let mut h = ui.new_child(UiBuilder::new().max_rect(header.shrink2(vec2(32.0, 0.0))).layout(Layout::top_down(Align::Min)));
    h.add_space(20.0);
    let (title, about) = if searching {
        (
            format!("Results for \u{201c}{q}\u{201d}"),
            match rows.len() {
                0 => "No results".to_string(),
                1 => "1 setting".to_string(),
                n => format!("{n} settings"),
            },
        )
    } else {
        (ed.v.page.title().to_string(), ed.v.page.about().to_string())
    };
    h.add(egui::Label::new(RichText::new(title).font(theme::semibold(20.0)).color(theme::TEXT)).truncate());
    h.add_space(2.0);
    h.add(egui::Label::new(RichText::new(about).size(12.5).color(MUTED)).truncate());
    // reset this page, at the top right
    let mut tr = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(full.right() - 300.0, full.top() + 24.0), vec2(268.0, 28.0))).layout(Layout::right_to_left(Align::Center)));
    if !searching && ed.v.page.rows().any(|r| r.reset.is_some()) {
        let changed = ed.v.page.rows().any(|r| r.modified(before));
        let b = tr.add_enabled(changed, egui::Button::new(RichText::new("Reset section").size(12.0).color(theme::TEXT2)).min_size(vec2(0.0, 26.0)));
        if b.clicked() {
            ed.v.confirm = Some(Confirm::Reset(Some(ed.v.page)));
        }
    }
    ui.painter().hline(full.x_range(), header.bottom(), Stroke::new(1.0, theme::BORDER));
    // the rows
    let body = Rect::from_min_max(pos2(full.left(), header.bottom() + 1.0), full.max);
    let mut b = ui.new_child(UiBuilder::new().max_rect(body).layout(Layout::top_down(Align::Min)));
    egui::ScrollArea::vertical().id_salt(("settings-scroll", if searching { "search" } else { ed.v.page.word() })).auto_shrink([false, false]).show(&mut b, |ui| {
        egui::Frame::new().inner_margin(Margin { left: 32, right: 32, top: 22, bottom: 28 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if rows.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(icon::SEARCH).font(theme::icons(28.0)).color(theme::TEXT4));
                    ui.add_space(8.0);
                    ui.label(RichText::new("No results").size(13.0).color(theme::TEXT2));
                });
            }
            draw_rows(ed, ui, &rows, searching);
        });
    });
}

/// Every option back to its default (the rows that reset; lists and buttons are not options).
pub fn reset_rows(s: &mut Settings, target: Option<Page>) {
    for r in ROWS.iter().filter(|r| target.is_none_or(|p| r.page == p)) {
        if let Some(f) = r.reset {
            f(s, defaults());
        }
    }
}

/// A small confirmation: a title, a few lines, Reset/Forget in red, Cancel. Enter confirms,
/// Esc cancels. Returns Some(true) once confirmed, Some(false) once cancelled.
fn confirm_modal(ctx: &egui::Context, title: &str, lines: &[String], verb: &str, can: bool) -> Option<bool> {
    let mut answer = None;
    let m = egui::Modal::new(Id::new("settings-confirm")).frame(egui::Frame::new().fill(theme::SURFACE3).stroke(Stroke::new(1.0, theme::BORDER2)).corner_radius(10).inner_margin(Margin::same(22))).backdrop_color(Color32::from_black_alpha(90)).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(RichText::new(title).font(theme::semibold(16.0)).color(theme::TEXT));
        ui.add_space(8.0);
        for (i, l) in lines.iter().enumerate() {
            if i == 0 {
                note(ui, l.clone(), theme::TEXT2);
                ui.add_space(2.0);
            } else {
                ui.label(RichText::new(format!("·  {l}")).size(12.5).color(theme::TEXT));
            }
        }
        ui.add_space(18.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ok = ui.add_enabled(can, egui::Button::new(RichText::new(verb).color(Color32::WHITE)).fill(theme::RED.gamma_multiply(0.85)).min_size(vec2(72.0, 28.0)));
            if ok.clicked() || (can && ui.input(|i| i.key_pressed(Key::Enter))) {
                answer = Some(true);
            }
            if ui.add(egui::Button::new("Cancel").min_size(vec2(72.0, 28.0))).clicked() {
                answer = Some(false);
            }
        });
    });
    if m.should_close() {
        answer = Some(false);
    }
    answer
}

/// The pending confirmation, drawn over the window; acts when confirmed.
fn confirm(ctx: &egui::Context, s: &mut Settings, v: &mut View) {
    let Some(c) = v.confirm.clone() else { return };
    let answer = match &c {
        Confirm::Reset(target) => {
            let changed: Vec<&Row> = ROWS.iter().filter(|r| target.is_none_or(|p| r.page == p) && r.modified(s)).collect();
            let title = match target {
                Some(p) => format!("Reset {}?", p.title()),
                None => "Reset all settings?".to_string(),
            };
            let mut lines = vec![];
            if changed.is_empty() {
                lines.push("Nothing to reset.".to_string());
            } else if target.is_none() {
                lines.push(format!("{} settings will be reset. Your words, the learned words and the per-app rules are kept.", changed.len()));
            } else {
                lines.push("These settings will be reset:".to_string());
                lines.extend(changed.iter().map(|r| r.label.to_string()));
            }
            let a = confirm_modal(ctx, &title, &lines, "Reset", !changed.is_empty());
            if a == Some(true) {
                reset_rows(s, *target);
            }
            a
        }
        Confirm::ForgetAll => {
            let a = confirm_modal(ctx, "Forget everything learned?", &["Words kept as typed, words learned from confident use, the import groups and the per-app words. words.txt is not touched. This cannot be undone.".to_string()], "Forget", true);
            if a == Some(true) {
                v.shared.send(Cmd::Forget(Forget::Everything));
                v.pages.learned.stale = true;
                v.toast("Everything learned is forgotten", true);
            }
            a
        }
        Confirm::ForgetGroup(g) => {
            let n = v.pages.learned.rows.iter().filter(|l| l.group.as_deref() == Some(g)).count();
            let a = confirm_modal(ctx, &format!("Remove the group \u{201c}{g}\u{201d}?"), &[format!("{n} imported words will be forgotten.")], "Remove", n > 0);
            if a == Some(true) {
                v.shared.send(Cmd::Forget(Forget::Group(g.clone())));
                v.pages.learned.stale = true;
                v.toast(format!("{n} words of \u{201c}{g}\u{201d} forgotten"), true);
            }
            a
        }
    };
    if answer.is_some() {
        v.confirm = None;
    }
}

/// What a changed option does to the running app, then the save. `before`: the settings when
/// the frame began. The engine thread re-reads the settings on `SettingsChanged`.
fn apply(v: &mut View, s: &Settings, before: &Settings) {
    if *s == *before {
        return;
    }
    {
        let mut shared = v.shared.settings.lock().unwrap_or_else(|e| e.into_inner());
        // (the engine thread writes rules and the on/off state too; a frame's edit wins only
        // over what the frame itself changed)
        *shared = s.clone();
        shared.save();
    }
    if s.enabled != before.enabled {
        v.shared.send(Cmd::SetOn(s.enabled));
    }
    v.shared.send(Cmd::SettingsChanged);
}

/// One frame of the window, in the root `Ui` (the whole client area, no background of its
/// own). Returns true when the window should close.
pub fn ui(v: &mut View, ui: &mut egui::Ui) -> bool {
    let ctx = &ui.ctx().clone();
    let before = v.shared.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let mut s = before.clone();

    // a shortcut being recorded takes every key (Esc cancels it, not the window)
    if v.recording
        && let Some(captured) = ctx.input(|i| crate::sys::hotkey::capture(&i.events))
    {
        match captured {
            crate::sys::hotkey::Capture::Cancel => {}
            crate::sys::hotkey::Capture::Clear => s.hotkey_toggle.clear(),
            crate::sys::hotkey::Capture::Set(k) => s.hotkey_toggle = k,
        }
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_))));
        v.recording = false;
    }
    let recording = v.recording;

    let typing = ctx.text_edit_focused();
    let popup = egui::Popup::is_any_open(ctx);
    let focus = ctx.memory(|m| m.focused());
    // Esc in the search: clears it and leaves it (the next Esc closes)
    if focus == Some(search_id()) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        v.search.clear();
        ctx.memory_mut(|m| m.surrender_focus(search_id()));
    }
    let (esc, find, up, down) = ctx.input_mut(|i| {
        if recording {
            return (false, false, false, false);
        }
        let esc = v.confirm.is_none() && !typing && !popup && v.shown && i.consume_key(Modifiers::NONE, Key::Escape);
        let find = i.consume_key(Modifiers::COMMAND, Key::F);
        let free = !typing && !popup && v.confirm.is_none() && focus.is_none();
        (esc, find, free && i.consume_key(Modifiers::NONE, Key::ArrowUp), free && i.consume_key(Modifiers::NONE, Key::ArrowDown))
    });
    if find {
        ctx.memory_mut(|m| m.request_focus(search_id()));
    }
    if up || down {
        let at = Page::ALL.iter().position(|p| *p == v.page).unwrap_or(0);
        v.page = Page::ALL[if up { at.saturating_sub(1) } else { (at + 1).min(Page::ALL.len() - 1) }];
        v.search.clear();
    }
    let mut close_now = esc && v.search.trim().is_empty();
    if esc && !v.search.trim().is_empty() {
        v.search.clear();
    }

    {
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, theme::SURFACE2);
        let side = Rect::from_min_size(full.min, vec2(SIDEBAR, full.height()));
        ui.painter().rect_filled(side, 0.0, theme::SURFACE);
        ui.painter().vline(side.right(), side.y_range(), Stroke::new(1.0, theme::BORDER));
        let mut ed = Ed { s: &mut s, v };
        let mut sb = ui.new_child(UiBuilder::new().max_rect(side).layout(Layout::top_down(Align::Min)));
        sidebar(&mut ed, &mut sb);
        let mut mn = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(side.right() + 1.0, full.top()), full.max)).layout(Layout::top_down(Align::Min)));
        // the sidebar changes no option: the frame's starting state still says what is modified
        content(&mut ed, &mut mn, &before);
        ui.allocate_rect(full, Sense::hover());
    }
    v.shown = true;
    v.focus_gained = false;
    confirm(ctx, &mut s, v);
    if let Some(act) = v.toasts.draw(ctx)
        && act == "Import"
    {
        v.page = Page::Words;
        v.search.clear();
        v.pages.wow.start(&v.shared);
    }
    apply(v, &s, &before);
    close_now |= std::mem::take(&mut v.close);
    close_now
}

/// The window's size to remember (points), when it changed.
pub fn remember_size(shared: &Shared, size: Vec2) {
    if let Ok(mut s) = shared.settings.lock() {
        let want = Some([size.x.round(), size.y.round()]);
        if s.settings_size != want {
            s.settings_size = want;
            s.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_option_that_resets_goes_back_to_its_default() {
        let mut s = Settings { enabled: false, start_with_windows: true, tray_click: TrayClick::Pause, incognito: true, typos: false, accents: false, capitals: false, sentence_capitals: false, reverts_to_learn: 4, cross_language_accents: false, strength: engine::Strength::Bold, uia_verify: false, english: EnglishVariant::Uk, french: false, layout_hint: "azerty".into(), hotkey_toggle: "Ctrl+F9".into(), data_url: "https://x".into(), auto_download_data: false, auto_off_us: 5000, hold_abort_ms: 80, verbose_log: true, ..Default::default() };
        // what the resets leave alone
        s.rules.push(crate::apps::Rule::exe("notepad.exe", crate::apps::Mode::Off, crate::apps::RuleKind::User));
        s.wow_import_offered = true;
        s.wow_root = r"D:\WoW".into();
        s.settings_size = Some([900.0, 600.0]);
        assert!(ROWS.iter().any(|r| r.modified(&s)));
        reset_rows(&mut s, None);
        let mut want = Settings::default();
        want.rules.push(crate::apps::Rule::exe("notepad.exe", crate::apps::Mode::Off, crate::apps::RuleKind::User));
        want.wow_import_offered = true;
        want.wow_root = r"D:\WoW".into();
        want.settings_size = Some([900.0, 600.0]);
        assert!(s == want, "{s:?}");
        assert!(!ROWS.iter().any(|r| r.modified(&s)));
    }

    #[test]
    fn a_section_reset_only_touches_its_page() {
        let mut s = Settings { typos: false, french: false, verbose_log: true, ..Default::default() };
        reset_rows(&mut s, Some(Page::Languages));
        assert!(s.french && !s.typos && s.verbose_log);
        reset_rows(&mut s, Some(Page::Advanced));
        assert!(!s.typos && !s.verbose_log);
    }

    #[test]
    fn search_finds_by_label_description_and_extra_words() {
        let find = |q: &str| ROWS.iter().filter(|r| r.matches(q)).map(|r| r.label).collect::<Vec<_>>();
        assert!(find("typos").contains(&"Typos"));
        assert!(find("UI Automation").contains(&"Check the field before correcting"));
        assert!(find("world of warcraft").contains(&"WoW character names"));
        assert!(find("link addon").contains(&"World of Warcraft"));
        assert!(find("hotkey toggle").contains(&"Turn on or off"));
        assert!(find("incognito").contains(&"Incognito"));
        assert!(find("memory").contains(&"Live"));
        assert!(find("advanced verbose").contains(&"Verbose log"), "the page title counts");
        assert!(find("zzzz").is_empty());
    }

    #[test]
    fn every_page_has_options_and_every_label_is_unique() {
        for p in Page::ALL {
            assert!(p.rows().next().is_some(), "{} is empty", p.title());
            assert_eq!(Page::from_word(p.word()), Some(p));
        }
        // (labels are the rows' ids: the reset dots and the controls are keyed on them)
        let mut labels: Vec<&str> = ROWS.iter().map(|r| r.label).collect();
        labels.sort_unstable();
        let n = labels.len();
        labels.dedup();
        assert_eq!(labels.len(), n);
    }

    #[test]
    fn marks_every_word() {
        let job = marked("Check the field before correcting", "field corr", FontId::proportional(12.0), MUTED, Color32::RED);
        let hits: Vec<&str> = job.sections.iter().filter(|s| s.format.background == Color32::RED).map(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0]).collect();
        assert_eq!(hits, ["field", "corr"]);
    }
}
