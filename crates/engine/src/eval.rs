//! The evaluation harness behind the `eval` binary: reads the test sets of
//! docs/M1-DATA-CONTRACT.md (`*.tsv` rows and `clean_*.txt` running text), replays them through
//! the engine with the session and window state the tags describe, and computes the metrics of
//! 02 §8.2: false corrections per 1,000 clean words, name mangling (first sighting vs seen
//! before), precision and recall (overall and distance-1 words of 4+ letters), accent precision
//! and recall, and latency. Also the coordinate-descent tuner of 02 §8.4.
//! Pure parts (tested): tag parsing, the clean-text tokeniser, the metrics (tests/names.rs).
//! Doc: docs/ENGINE.md §8.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::context::{Context, Decision, FieldKind, TypingStats};
use crate::keyboard::Layout;
use crate::token::{Chars, osa_distance, token_hash};
use crate::{Engine, Trace};

/// One test row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub before: String,
    pub typed: String,
    pub expected: String,
    pub lang: String,
    pub kind: String,
    pub first: bool,
    pub window: Vec<String>,
    pub boundary: char,
    pub layout: Layout,
    pub src: String,
}

/// Parse one TSV test file (header line first).
pub fn parse_rows(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if i == 0 && line.starts_with("id\t") {
            continue;
        }
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 4 {
            continue;
        }
        let tags = f.get(4).copied().unwrap_or("");
        let mut row = Row {
            id: f[0].to_string(),
            before: f[1].to_string(),
            typed: f[2].to_string(),
            expected: f[3].to_string(),
            lang: String::new(),
            kind: String::new(),
            first: false,
            window: Vec::new(),
            boundary: ' ',
            layout: Layout::UsIntl,
            src: String::new(),
        };
        for tag in tags.split(';') {
            let Some((k, v)) = tag.split_once('=') else { continue };
            match k.trim() {
                "lang" => row.lang = v.to_string(),
                "kind" => row.kind = v.to_string(),
                "first" => row.first = v == "yes",
                "window" => row.window = v.split('|').filter(|w| !w.is_empty()).map(|w| w.to_string()).collect(),
                "boundary" => row.boundary = v.chars().next().unwrap_or(' '),
                "layout" => row.layout = Layout::parse(v).unwrap_or(Layout::UsIntl),
                "src" => row.src = v.to_string(),
                _ => {}
            }
        }
        rows.push(row);
    }
    rows
}

/// Words of a clean text file: (byte offset of the word, the word without trailing punctuation).
pub fn tokenise_clean(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut comment = false;
    let mut line_start = true;
    for (i, ch) in text.char_indices() {
        // (a line starting with '#' is a comment, not text)
        if line_start && ch == '#' {
            comment = true;
        }
        line_start = ch == '\n';
        if ch == '\n' {
            comment = false;
        }
        if comment {
            continue;
        }
        match (start, ch.is_whitespace()) {
            (None, false) => start = Some(i),
            (Some(s), true) => {
                out.push((s, &text[s..i]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, &text[s..]));
    }
    // (trailing punctuation is the boundary key, not part of the word; wrapping quotes stay)
    out.into_iter()
        .filter_map(|(s, tok)| {
            let trimmed = tok.trim_end_matches(['.', ',', ';', ':', '!', '?', '…', ')', ']', '"', '»', '”', '’', '\'']);
            if trimmed.chars().any(|c| c.is_alphanumeric()) { Some((s, trimmed)) } else { None }
        })
        .collect()
}

/// Running totals.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Metrics {
    pub rows: usize,
    /// clean rows and clean-text words
    pub clean_words: usize,
    pub false_corrections: usize,
    pub false_casing_changes: usize,
    pub names_first: usize,
    pub names_first_mangled: usize,
    pub names_seen: usize,
    pub names_seen_mangled: usize,
    /// the near-word names (one edit from a common word): the case 02 §4.2 cannot solve locally
    pub names_near: usize,
    pub names_near_mangled: usize,
    /// kind=realword rows (v1 leaves them): changed at all / changed to the gold
    pub realword: usize,
    pub realword_changed: usize,
    pub realword_fixed: usize,
    /// rows with expected != typed, outside names
    pub gold: usize,
    pub gold_fixed: usize,
    /// changes made outside names (clean rows included)
    pub changed: usize,
    pub changed_right: usize,
    pub gold_d1_4: usize,
    pub gold_d1_4_fixed: usize,
    pub accent_gold: usize,
    pub accent_fixed: usize,
    pub accent_changed: usize,
    pub accent_changed_right: usize,
    #[serde(skip)]
    pub latencies_ns: Vec<u64>,
    pub p50_us: f64,
    pub p99_us: f64,
    pub max_us: f64,
}

impl Metrics {
    pub fn add(&mut self, o: &Metrics) {
        self.rows += o.rows;
        self.clean_words += o.clean_words;
        self.false_corrections += o.false_corrections;
        self.false_casing_changes += o.false_casing_changes;
        self.names_first += o.names_first;
        self.names_first_mangled += o.names_first_mangled;
        self.names_seen += o.names_seen;
        self.names_seen_mangled += o.names_seen_mangled;
        self.names_near += o.names_near;
        self.names_near_mangled += o.names_near_mangled;
        self.realword += o.realword;
        self.realword_changed += o.realword_changed;
        self.realword_fixed += o.realword_fixed;
        self.gold += o.gold;
        self.gold_fixed += o.gold_fixed;
        self.changed += o.changed;
        self.changed_right += o.changed_right;
        self.gold_d1_4 += o.gold_d1_4;
        self.gold_d1_4_fixed += o.gold_d1_4_fixed;
        self.accent_gold += o.accent_gold;
        self.accent_fixed += o.accent_fixed;
        self.accent_changed += o.accent_changed;
        self.accent_changed_right += o.accent_changed_right;
        self.latencies_ns.extend_from_slice(&o.latencies_ns);
    }

    pub fn finish(&mut self) {
        let mut l = self.latencies_ns.clone();
        l.sort_unstable();
        let pct = |p: f64| -> f64 {
            if l.is_empty() {
                return 0.0;
            }
            let i = ((l.len() as f64 - 1.0) * p).round() as usize;
            l[i.min(l.len() - 1)] as f64 / 1000.0
        };
        self.p50_us = pct(0.5);
        self.p99_us = pct(0.99);
        self.max_us = l.last().map_or(0.0, |v| *v as f64 / 1000.0);
    }

    pub fn fcr_per_1000(&self) -> f64 {
        if self.clean_words == 0 { 0.0 } else { self.false_corrections as f64 * 1000.0 / self.clean_words as f64 }
    }
    pub fn names_first_per_1000(&self) -> f64 {
        if self.names_first == 0 { 0.0 } else { self.names_first_mangled as f64 * 1000.0 / self.names_first as f64 }
    }
    pub fn names_seen_per_1000(&self) -> f64 {
        if self.names_seen == 0 { 0.0 } else { self.names_seen_mangled as f64 * 1000.0 / self.names_seen as f64 }
    }
    pub fn names_near_per_1000(&self) -> f64 {
        if self.names_near == 0 { 0.0 } else { self.names_near_mangled as f64 * 1000.0 / self.names_near as f64 }
    }
    pub fn precision(&self) -> f64 {
        if self.changed == 0 { 1.0 } else { self.changed_right as f64 / self.changed as f64 }
    }
    pub fn recall(&self) -> f64 {
        if self.gold == 0 { 0.0 } else { self.gold_fixed as f64 / self.gold as f64 }
    }
    pub fn recall_d1_4(&self) -> f64 {
        if self.gold_d1_4 == 0 { 0.0 } else { self.gold_d1_4_fixed as f64 / self.gold_d1_4 as f64 }
    }
    pub fn accent_precision(&self) -> f64 {
        if self.accent_changed == 0 { 1.0 } else { self.accent_changed_right as f64 / self.accent_changed as f64 }
    }
    pub fn accent_recall(&self) -> f64 {
        if self.accent_gold == 0 { 0.0 } else { self.accent_fixed as f64 / self.accent_gold as f64 }
    }

    /// Do the numbers meet SPEC §5 / 02 §8.3?
    pub fn meets_targets(&self) -> bool {
        self.fcr_per_1000() <= 1.0 && self.names_seen_mangled == 0 && self.names_first_per_1000() <= 5.0 && self.precision() >= 0.97 && self.recall_d1_4() >= 0.70
    }
}

/// A wrong change (or, with `missed`, a gold change the engine did not make), for the dumps.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Error {
    pub missed: bool,
    pub file: String,
    pub id: String,
    pub before: String,
    pub typed: String,
    pub expected: String,
    pub got: String,
    pub kind: String,
    pub trace: Trace,
}

/// How to run.
#[derive(Clone, Debug)]
pub struct Options {
    /// Previously typed words of a clean file protect later ones (the app's own-output rule).
    pub window_from_text: bool,
    /// Collect wrong changes and misses (slower: calls `explain`).
    pub collect_errors: bool,
    /// P(fr) prior for rows tagged lang=fr / lang=en (the app's per-app history stand-in).
    pub prior_fr: f32,
    pub prior_en: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options { window_from_text: true, collect_errors: true, prior_fr: 0.7, prior_en: 0.3 }
    }
}

fn is_letters_ge(s: &str, n: usize) -> bool {
    s.chars().filter(|c| c.is_alphabetic()).count() >= n
}

fn same_ignoring_case(a: &str, b: &str) -> bool {
    a.chars().map(crate::token::lower).eq(b.chars().map(crate::token::lower))
}

/// Equal except for the case of the first character (a field-start capital on a lowercase gold).
fn same_but_first_case(a: &str, b: &str) -> bool {
    let (mut ca, mut cb) = (a.chars(), b.chars());
    match (ca.next(), cb.next()) {
        (Some(x), Some(y)) => crate::token::lower(x) == crate::token::lower(y) && ca.eq(cb),
        (None, None) => true,
        _ => false,
    }
}

/// Run one TSV file's rows. The engine's session state is reset per name row as the tags say.
pub fn run_rows(engine: &mut Engine, file: &str, rows: &[Row], opts: &Options, errors: &mut Vec<Error>) -> Metrics {
    let mut m = Metrics::default();
    // (each file starts from nothing learned: a run must not teach the engine the test set)
    engine.reset_personal();
    engine.on_session_start();
    for row in rows {
        let window: HashSet<u64> = row.window.iter().map(|w| token_hash(w)).collect();
        let is_name = row.kind == "name";
        if is_name {
            // (every name row is a first contact: nothing learned, a fresh session; "seen before"
            // means exactly one prior confident sighting in this session)
            engine.reset_personal();
            engine.on_session_start();
            if !row.first {
                engine.on_word_typed(&row.expected, Some(TypingStats::default()), None);
            }
        }
        // (a test row is a word typed in one go: confident. The lang tag stands in for the
        // per-app language history the app would have: a prior, not a decision.)
        let prior = match row.lang.as_str() {
            "fr" => Some(opts.prior_fr),
            "en" => Some(opts.prior_en),
            _ => None,
        };
        // (the contract's context_before ends at the previous word; the key between them was a
        // space, unless the context ends with an elision apostrophe: "l'" + "ecole")
        let before_text = if row.before.is_empty() || row.before.ends_with(char::is_whitespace) || row.before.ends_with(['\'', '’']) { row.before.clone() } else { format!("{} ", row.before) };
        let ctx = Context {
            before: &before_text,
            typed: &row.typed,
            boundary: row.boundary,
            layout: row.layout,
            field: FieldKind::Text,
            caps_lock: false,
            stats: Some(TypingStats::default()),
            window_words: if window.is_empty() { None } else { Some(&window) },
            app: None,
            p_fr_prior: prior,
            after: "",
        };
        let t0 = Instant::now();
        let d = engine.decide(&ctx);
        m.latencies_ns.push(t0.elapsed().as_nanos() as u64);
        let got = match &d {
            Decision::Replace { text, .. } => text.as_str(),
            Decision::Leave => row.typed.as_str(),
        };
        m.rows += 1;
        // (at a field start the engine adds a sentence capital; a lowercase gold does not argue
        // with that, except in the capitals set, whose rows are about the capital itself)
        let lenient = row.before.trim().is_empty() && row.kind != "caps" && !is_name;
        let changed = if lenient { !same_but_first_case(got, &row.typed) } else { got != row.typed };
        let right = if lenient { same_but_first_case(got, &row.expected) } else { got == row.expected };
        let gold_change = row.expected != row.typed;
        if row.kind == "realword" {
            // (v1 leaves real words alone; these rows are reported apart and never count as gold)
            m.realword += 1;
            if changed {
                m.realword_changed += 1;
                if right {
                    m.realword_fixed += 1;
                }
            }
        } else if is_name && row.src.contains("near-word") {
            m.names_near += 1;
            if changed {
                m.names_near_mangled += 1;
            }
        } else if is_name {
            if row.first {
                m.names_first += 1;
                if changed {
                    m.names_first_mangled += 1;
                }
            } else {
                m.names_seen += 1;
                if changed {
                    m.names_seen_mangled += 1;
                }
            }
        } else {
            if !gold_change {
                m.clean_words += 1;
                if changed {
                    m.false_corrections += 1;
                    if same_ignoring_case(got, &row.typed) {
                        m.false_casing_changes += 1;
                    }
                }
            } else {
                m.gold += 1;
                if right {
                    m.gold_fixed += 1;
                }
                let a: Vec<char> = row.typed.chars().map(crate::token::lower).collect();
                let b: Vec<char> = row.expected.chars().map(crate::token::lower).collect();
                if is_letters_ge(&row.typed, 4) && Chars::new(&row.typed).is_some() && osa_distance(&a, &b, 2) == 1 && !same_ignoring_case(&row.typed, &row.expected) {
                    m.gold_d1_4 += 1;
                    if right {
                        m.gold_d1_4_fixed += 1;
                    }
                }
            }
            if changed {
                m.changed += 1;
                if right {
                    m.changed_right += 1;
                }
            }
            if row.kind == "accent" {
                if gold_change {
                    m.accent_gold += 1;
                    if right {
                        m.accent_fixed += 1;
                    }
                }
                if changed {
                    m.accent_changed += 1;
                    if right {
                        m.accent_changed_right += 1;
                    }
                }
            }
        }
        if opts.collect_errors && row.kind != "realword" && !right && (changed || gold_change) {
            let (_, trace) = engine.explain(&ctx);
            errors.push(Error { missed: !changed, file: file.to_string(), id: row.id.clone(), before: row.before.clone(), typed: row.typed.clone(), expected: row.expected.clone(), got: got.to_string(), kind: row.kind.clone(), trace });
        }
    }
    m
}

/// Run one clean text file: no word may change. The session sees each word as typed.
pub fn run_clean(engine: &mut Engine, file: &str, text: &str, opts: &Options, errors: &mut Vec<Error>) -> Metrics {
    let mut m = Metrics::default();
    engine.reset_personal();
    engine.on_session_start();
    let mut window: HashSet<u64> = HashSet::new();
    for (off, word) in tokenise_clean(text) {
        let before = &text[..off];
        let after = &text[off + word.len()..];
        let boundary = after.chars().next().unwrap_or(' ');
        let ctx = Context {
            before,
            typed: word,
            boundary,
            layout: Layout::UsIntl,
            field: FieldKind::Text,
            caps_lock: false,
            stats: Some(TypingStats::default()),
            window_words: if opts.window_from_text { Some(&window) } else { None },
            app: None,
            p_fr_prior: None,
            after: "",
        };
        let t0 = Instant::now();
        let d = engine.decide(&ctx);
        m.latencies_ns.push(t0.elapsed().as_nanos() as u64);
        m.rows += 1;
        m.clean_words += 1;
        if let Decision::Replace { text: got, .. } = &d {
            m.false_corrections += 1;
            if same_ignoring_case(got, word) {
                m.false_casing_changes += 1;
            }
            if opts.collect_errors {
                let (_, trace) = engine.explain(&ctx);
                let tail: String = before.chars().rev().take(40).collect::<Vec<_>>().into_iter().rev().collect();
                errors.push(Error { missed: false, file: file.to_string(), id: format!("@{off}"), before: tail, typed: word.to_string(), expected: word.to_string(), got: got.clone(), kind: "clean".into(), trace });
            }
        }
        engine.on_word_typed(word, Some(TypingStats::default()), None);
        if opts.window_from_text {
            window.insert(token_hash(word.trim_matches(|c: char| !c.is_alphanumeric())));
        }
    }
    m
}

/// A loaded test set.
pub struct TestSet {
    pub files: Vec<(String, Vec<Row>)>,
    pub clean: Vec<(String, String)>,
}

impl TestSet {
    /// Every `*.tsv` and `clean_*.txt` in the given folders (missing folders are skipped).
    pub fn load(dirs: &[PathBuf]) -> std::io::Result<TestSet> {
        let mut set = TestSet { files: Vec::new(), clean: Vec::new() };
        for dir in dirs {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            paths.sort();
            for path in paths {
                let name = format!("{}/{}", dir.file_name().and_then(|s| s.to_str()).unwrap_or(""), path.file_name().and_then(|s| s.to_str()).unwrap_or(""));
                let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if ext == "tsv" {
                    let text = std::fs::read_to_string(&path)?;
                    set.files.push((name, parse_rows(&text)));
                } else if ext == "txt" && stem.starts_with("clean_") {
                    set.clean.push((name, std::fs::read_to_string(&path)?));
                }
            }
        }
        Ok(set)
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.clean.is_empty()
    }

    /// Keep only the files whose name contains `needle`.
    pub fn only(&mut self, needle: &str) {
        self.files.retain(|(n, _)| n.contains(needle));
        self.clean.retain(|(n, _)| n.contains(needle));
    }

    /// Run everything: per-file metrics and the overall total.
    pub fn run(&self, engine: &mut Engine, opts: &Options, errors: &mut Vec<Error>) -> (Vec<(String, Metrics)>, Metrics) {
        let mut per_file = Vec::new();
        let mut total = Metrics::default();
        for (name, rows) in &self.files {
            let mut m = run_rows(engine, name, rows, opts, errors);
            m.finish();
            total.add(&m);
            per_file.push((name.clone(), m));
        }
        for (name, text) in &self.clean {
            let mut m = run_clean(engine, name, text, opts, errors);
            m.finish();
            total.add(&m);
            per_file.push((name.clone(), m));
        }
        total.finish();
        (per_file, total)
    }
}

/// The tuner's objective: recall on distance-1 words of 4+ letters, with heavy penalties for
/// every missed target (02 §8.4: maximise recall subject to the targets).
pub fn objective(m: &Metrics) -> f64 {
    let mut score = m.recall_d1_4() + 0.2 * m.recall();
    score -= 2.0 * (m.fcr_per_1000() - 1.0).max(0.0);
    score -= 5.0 * m.names_seen_mangled as f64;
    score -= 1.0 * (m.names_first_per_1000() - 5.0).max(0.0);
    score -= 20.0 * (0.97 - m.precision()).max(0.0);
    score
}

/// Coordinate descent over the named parameters and their candidate values.
pub fn tune(engine: &mut Engine, set: &TestSet, grid: &[(&str, Vec<f64>)], passes: usize, log: &mut dyn FnMut(&str)) -> crate::Params {
    let opts = Options { collect_errors: false, ..Default::default() };
    let mut errors = Vec::new();
    let mut best_params = engine.params().clone();
    let (_, m) = set.run(engine, &opts, &mut errors);
    let mut best = objective(&m);
    log(&format!("start: objective {best:.4} recall_d1_4 {:.3} fcr {:.2} precision {:.3}", m.recall_d1_4(), m.fcr_per_1000(), m.precision()));
    for pass in 0..passes {
        let mut improved = false;
        for (name, values) in grid {
            for &v in values {
                let mut p = best_params.clone();
                if !p.set(name, &v.to_string()) {
                    continue;
                }
                engine.set_params(p.clone());
                let (_, m) = set.run(engine, &opts, &mut errors);
                let o = objective(&m);
                if o > best + 1e-6 {
                    log(&format!("pass {pass}: {name}={v} -> {o:.4} (recall_d1_4 {:.3}, fcr {:.2}, names {}/{:.1}, precision {:.3})", m.recall_d1_4(), m.fcr_per_1000(), m.names_seen_mangled, m.names_first_per_1000(), m.precision()));
                    best = o;
                    best_params = p;
                    improved = true;
                }
            }
        }
        if !improved {
            break;
        }
    }
    engine.set_params(best_params.clone());
    best_params
}

/// Random search over the whole grid at once (`samples` draws, a fixed seed), keeping the best,
/// before coordinate descent refines it: coordinate descent alone walks from the start along one
/// axis at a time and settles where the first axis it tried happened to lead.
pub fn tune_random(engine: &mut Engine, set: &TestSet, grid: &[(&str, Vec<f64>)], samples: usize, log: &mut dyn FnMut(&str)) -> crate::Params {
    let opts = Options { collect_errors: false, ..Default::default() };
    let mut errors = Vec::new();
    let mut best_params = engine.params().clone();
    let (_, m) = set.run(engine, &opts, &mut errors);
    let mut best = objective(&m);
    // (splitmix64: deterministic, no crate)
    let mut state: u64 = 0x5eed_1234_abcd_0001;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    for i in 0..samples {
        let mut p = best_params.clone();
        // (change about a third of the axes per draw, so the walk stays near the best so far)
        for (name, values) in grid {
            if next() % 3 == 0 {
                let v = values[(next() % values.len() as u64) as usize];
                p.set(name, &v.to_string());
            }
        }
        engine.set_params(p.clone());
        let (_, m) = set.run(engine, &opts, &mut errors);
        let o = objective(&m);
        if o > best + 1e-6 {
            log(&format!("draw {i}: {o:.4} (recall_d1_4 {:.3}, fcr {:.2}, names {}/{:.1}, precision {:.3})", m.recall_d1_4(), m.fcr_per_1000(), m.names_seen_mangled, m.names_first_per_1000(), m.precision()));
            best = o;
            best_params = p;
        }
    }
    engine.set_params(best_params.clone());
    best_params
}

/// The default test folders under a project root.
pub fn default_dirs(root: &Path) -> Vec<PathBuf> {
    vec![root.join("data").join("eval"), root.join("data").join("eval-private")]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_tags_parse() {
        let rows = parse_rows("id\tcontext_before\ttyped\texpected\ttags\nnm-0008\tWe met in Thrallmar, and\tThrallmar\tThrallmar\tlang=en;kind=name;window=Thrallmar|Hellfire;layout=azerty;boundary=.\n");
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.kind, "name");
        assert_eq!(r.window, vec!["Thrallmar", "Hellfire"]);
        assert_eq!(r.layout, Layout::Azerty);
        assert_eq!(r.boundary, '.');
        assert!(!r.first);
    }

    #[test]
    fn clean_text_tokens_keep_their_offsets_and_drop_trailing_punctuation() {
        let t = "# a comment line\nHello, world! \"Quoted\" (yes). 3.14 ok\n# another";
        let toks = tokenise_clean(t);
        let words: Vec<&str> = toks.iter().map(|(_, w)| *w).collect();
        assert_eq!(words, vec!["Hello", "world", "\"Quoted", "(yes", "3.14", "ok"]);
        assert_eq!(&t[toks[1].0..toks[1].0 + 5], "world");
    }

    #[test]
    fn percentiles() {
        let mut m = Metrics { latencies_ns: (1..=100).map(|i| i * 1000).collect(), ..Default::default() };
        m.finish();
        assert!((m.p50_us - 50.0).abs() <= 1.0);
        assert!((m.p99_us - 99.0).abs() <= 1.0);
        assert_eq!(m.max_us, 100.0);
    }
}
