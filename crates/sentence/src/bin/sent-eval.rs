//! sent-eval: the bench of the sentence model. Types each test sentence word by word, as the
//! app would: the engine decides at every boundary, then the second look reviews the words that
//! are due. Reports, per error type, how many errors the engine fixed and how many more the
//! second look fixed; false changes per 1,000 clean words; words with a capital touched (must
//! be 0); latency per decision.
//!
//!   sent-eval --build [--per-type N] [--seed N]   write data/eval/sentence_{en,fr}.tsv
//!   sent-eval [--split dev|test|all] [--lang en|fr] [--type T] [--limit N] [--no-llm] [--no-read-ahead] [--param name=value] [--strength careful|balanced|bold]
//!             [--set name=value]... [--log looks.tsv] [--dump-false N] [--dump-misses N]
//!   sent-eval --explain "text before the caret" [--lang fr]
//!   sent-eval --clean-file FILE [--lang fr]       text taken as right: counts the changes, prints no text
//!   sent-eval --forms "walk went" [--lang fr]     the inflection family of each word
//! Sets: --suite sentence|grammar|all (data/eval/sentence_*.tsv, grammar_*.tsv).
//! Paths: --root DIR (the repo, default .), --dll-dir DIR, --model FILE, --threads N,
//! --sequential (one pass per variant), --gpu-layers N (0: CPU even with a GPU backend in the DLL
//! folder), --verbose-llama (llama.cpp's own log: backend, device). Doc: docs/research/M3-sentence.md §5.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use engine::{Context, DataSet, Decision, Engine, Params, Strength, TypingStats};
use sentence::inject::{ErrorType, GrammarLex, Lexicon, Rng, Site, grammar_sites, sentences, sites, with_word};
use sentence::words::split;
use sentence::{Config, Confusions, Env, Families, Fix, Lang, Llama, LlamaConfig, Lm, Reviewer, Token};

const HEADER: &str = "# WinAutocorrect sentence-level test set, built by `sent-eval --build` (crates/sentence).\n\
# Sentences: Tatoeba (CC BY 2.0 FR), taken from clean_*.txt and typos_*.tsv; see sentence_ATTRIBUTION.md.\n\
# Three columns (fewer than the four of the engine's word-level sets, so the engine's eval reads no row here):\n\
# tags<TAB>typed<TAB>clean. Tags: id, lang, type (clean or the error type), word (index of the wrong word), split.\n";

const GRAMMAR_HEADER: &str = "# WinAutocorrect grammar test set, built by `sent-eval --build` (crates/sentence, docs/research/M3b-grammar.md).\n\
# The sentences of sentence_*.tsv (Tatoeba, CC BY 2.0 FR; see sentence_ATTRIBUTION.md), each with one word put in\n\
# another form of itself by the program: agreement, number, tense, participle. Same three columns and tags.\n";

const ATTRIBUTION: &str = "# Attribution for the sentence-level evaluation set\n\n\
`sentence_en.tsv` and `sentence_fr.tsv` are test data for WinAutocorrect's sentence model, built by\n\
`sent-eval --build` (crates/sentence/src/bin/sent-eval.rs) from the public sets in this folder only.\n\n\
- The sentences come from `clean_en.txt`, `clean_fr.txt` and the context sentences of `typos_en.tsv`\n\
  and `typos_fr.tsv`, which come from [Tatoeba](https://tatoeba.org), licensed\n\
  [CC BY 2.0 FR](https://creativecommons.org/licenses/by/2.0/fr/). The individual sentences were written\n\
  by Tatoeba contributors (see `ATTRIBUTION.md`).\n\
- The `typed` column is the same sentence with one error put in by the program (a keyboard slip, an\n\
  extra key, a swapped confusable word, a dropped apostrophe, a verb agreement slip, a French\n\
  homophone or -er / -é ending; in `grammar_en.tsv` and `grammar_fr.tsv`, built from the same\n\
  sentences: another form of the same word, wrong for agreement, number or tense). The errors are synthetic; the rows are distributed under the same\n\
  CC BY 2.0 FR terms as the sentences.\n\
- Nothing from `data/eval-private/` and nothing written by the user is in these files.\n";

struct Args {
    root: PathBuf,
    dll_dir: Option<PathBuf>,
    model: Option<PathBuf>,
    threads: i32,
    sequential: bool,
    build: bool,
    per_type: usize,
    seed: u64,
    split: String,
    lang: Option<String>,
    kind: Option<String>,
    limit: usize,
    no_llm: bool,
    /// No read-ahead: the engine decides each word at its own boundary only.
    no_read_ahead: bool,
    /// The read-ahead changes only words left as typed, never a word the engine corrected.
    no_switch: bool,
    /// the engine strength (the app default: balanced)
    strength: Strength,
    sets: Vec<(String, f32)>,
    /// Engine parameters (`--param name=value`).
    params: Vec<(String, String)>,
    /// The engine's binary data (default: data/build/bin under the root).
    bin: Option<PathBuf>,
    log: Option<PathBuf>,
    dump_false: usize,
    dump_misses: usize,
    /// Print every change of the second look, right or wrong, with its kind.
    dump_look: bool,
    explain: Option<String>,
    forms: Vec<String>,
    preamble_en: Option<String>,
    preamble_fr: Option<String>,
    suite: String,
    clean_file: Option<PathBuf>,
    /// The reviewed list of changes that repair a mistake of the source text
    /// (default: data/eval/web_en_accepted.tsv under the root, when it exists).
    accepted: Option<PathBuf>,
    /// Run only the rows whose id is a line of this file.
    ids: Option<PathBuf>,
    gpu_layers: Option<i32>,
    verbose_llama: bool,
}

fn parse_args() -> Args {
    let mut a = Args {
        root: PathBuf::from("."),
        dll_dir: None,
        model: None,
        threads: 8,
        sequential: false,
        build: false,
        per_type: 150,
        seed: 20261206,
        split: "test".to_string(),
        lang: None,
        kind: None,
        limit: usize::MAX,
        no_llm: false,
        no_read_ahead: false,
        no_switch: false,
        strength: Strength::Balanced,
        sets: Vec::new(),
        params: Vec::new(),
        bin: None,
        log: None,
        dump_false: 0,
        dump_misses: 0,
        dump_look: false,
        explain: None,
        forms: Vec::new(),
        preamble_en: None,
        preamble_fr: None,
        suite: "all".to_string(),
        clean_file: None,
        accepted: None,
        ids: None,
        gpu_layers: None,
        verbose_llama: false,
    };
    let mut it = std::env::args().skip(1);
    let need = |it: &mut dyn Iterator<Item = String>, flag: &str| -> String {
        it.next().unwrap_or_else(|| {
            eprintln!("sent-eval: {flag} needs a value");
            std::process::exit(2)
        })
    };
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--root" => a.root = PathBuf::from(need(&mut it, &flag)),
            "--bin" => a.bin = Some(PathBuf::from(need(&mut it, &flag))),
            "--dll-dir" => a.dll_dir = Some(PathBuf::from(need(&mut it, &flag))),
            "--model" => a.model = Some(PathBuf::from(need(&mut it, &flag))),
            "--threads" => a.threads = need(&mut it, &flag).parse().unwrap_or(8),
            "--sequential" => a.sequential = true,
            "--gpu-layers" => a.gpu_layers = need(&mut it, &flag).parse().ok(),
            "--verbose-llama" => a.verbose_llama = true,
            "--build" => a.build = true,
            "--per-type" => a.per_type = need(&mut it, &flag).parse().unwrap_or(150),
            "--seed" => a.seed = need(&mut it, &flag).parse().unwrap_or(1),
            "--split" => a.split = need(&mut it, &flag),
            "--lang" => a.lang = Some(need(&mut it, &flag)),
            "--type" => a.kind = Some(need(&mut it, &flag)),
            "--limit" => a.limit = need(&mut it, &flag).parse().unwrap_or(usize::MAX),
            "--no-llm" => a.no_llm = true,
            "--no-read-ahead" => a.no_read_ahead = true,
            "--no-switch" => a.no_switch = true,
            "--strength" => {
                a.strength = match need(&mut it, &flag).as_str() {
                    "careful" => Strength::Careful,
                    "bold" => Strength::Bold,
                    _ => Strength::Balanced,
                }
            }
            "--set" => {
                let kv = need(&mut it, &flag);
                match kv.split_once('=').and_then(|(k, v)| v.parse::<f32>().ok().map(|v| (k.to_string(), v))) {
                    Some(pair) => a.sets.push(pair),
                    None => {
                        eprintln!("sent-eval: --set needs name=value, not {kv}");
                        std::process::exit(2);
                    }
                }
            }
            "--param" => {
                let kv = need(&mut it, &flag);
                match kv.split_once('=') {
                    Some((k, v)) => a.params.push((k.to_string(), v.to_string())),
                    None => {
                        eprintln!("sent-eval: --param needs name=value, not {kv}");
                        std::process::exit(2);
                    }
                }
            }
            "--log" => a.log = Some(PathBuf::from(need(&mut it, &flag))),
            "--dump-false" => a.dump_false = need(&mut it, &flag).parse().unwrap_or(20),
            "--dump-look" => a.dump_look = true,
            "--dump-misses" => a.dump_misses = need(&mut it, &flag).parse().unwrap_or(20),
            "--explain" => a.explain = Some(need(&mut it, &flag)),
            "--suite" => a.suite = need(&mut it, &flag),
            "--clean-file" => a.clean_file = Some(PathBuf::from(need(&mut it, &flag))),
            "--accepted" => a.accepted = Some(PathBuf::from(need(&mut it, &flag))),
            "--ids" => a.ids = Some(PathBuf::from(need(&mut it, &flag))),
            "--preamble-en" => a.preamble_en = Some(need(&mut it, &flag).replace("\\n", "\n")),
            "--preamble-fr" => a.preamble_fr = Some(need(&mut it, &flag).replace("\\n", "\n")),
            "--forms" => a.forms = need(&mut it, &flag).split_whitespace().map(|w| w.to_string()).collect(),
            "-h" | "--help" => {
                println!("sent-eval --build [--per-type N] [--seed N]\nsent-eval [--split dev|test|all] [--lang en|fr] [--type T] [--limit N] [--no-llm] [--set name=value]... [--log FILE] [--dump-false N] [--dump-misses N]\nsent-eval --explain TEXT [--lang fr]\ncommon: [--root DIR] [--bin DIR] [--dll-dir DIR] [--model FILE] [--threads N] [--sequential]");
                std::process::exit(0);
            }
            other => {
                eprintln!("sent-eval: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    a
}

/// A scripted stand-in when `--no-llm` runs the engine alone: never asked anything.
struct NoLm;

impl Lm for NoLm {
    fn tokenize(&self, _text: &str) -> Vec<Token> {
        Vec::new()
    }
    fn score(&mut self, _prefix: &[Token], _variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        Err("no model".to_string())
    }
    fn start_token(&self) -> Token {
        0
    }
}

/// Either model behind one type, so the bench has one code path.
enum AnyLm {
    Llama(Box<Llama>),
    None(NoLm),
}

impl Lm for AnyLm {
    fn tokenize(&self, text: &str) -> Vec<Token> {
        match self {
            AnyLm::Llama(l) => l.tokenize(text),
            AnyLm::None(n) => n.tokenize(text),
        }
    }
    fn score(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        match self {
            AnyLm::Llama(l) => l.score(prefix, variants),
            AnyLm::None(n) => n.score(prefix, variants),
        }
    }
    fn score_aside(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        match self {
            AnyLm::Llama(l) => l.score_aside(prefix, variants),
            AnyLm::None(n) => n.score_aside(prefix, variants),
        }
    }
    fn start_token(&self) -> Token {
        match self {
            AnyLm::Llama(l) => l.start_token(),
            AnyLm::None(n) => n.start_token(),
        }
    }
    fn has_fast_next(&self) -> bool {
        match self {
            AnyLm::Llama(l) => l.has_fast_next(),
            AnyLm::None(n) => n.has_fast_next(),
        }
    }
    fn score_next(&mut self, prefix: &[Token], tokens: &[Token]) -> Result<Vec<f32>, String> {
        match self {
            AnyLm::Llama(l) => l.score_next(prefix, tokens),
            AnyLm::None(n) => n.score_next(prefix, tokens),
        }
    }
}

#[derive(Clone, Debug)]
struct Row {
    id: String,
    lang: Lang,
    kind: Option<ErrorType>,
    word: usize,
    split: String,
    typed: String,
    clean: String,
    /// "sentence" (the M3 set), "grammar", "web" or "web-private"
    suite: &'static str,
    /// the type tag as written: an `ErrorType` name, "clean", or a web-set type (swap, key,
    /// drop, double, extra, apostrophe, misspell, typo-real, realword)
    type_name: String,
}

fn parse_rows(text: &str, suite: &'static str) -> Vec<Row> {
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 3 {
            continue;
        }
        let mut row = Row { id: String::new(), lang: Lang::En, kind: None, word: 0, split: String::new(), typed: f[1].to_string(), clean: f[2].to_string(), suite, type_name: "clean".to_string() };
        for tag in f[0].split(';') {
            let Some((k, v)) = tag.split_once('=') else { continue };
            match k {
                "id" => row.id = v.to_string(),
                "lang" => row.lang = if v == "fr" { Lang::Fr } else { Lang::En },
                "type" => {
                    row.kind = ErrorType::parse(v);
                    row.type_name = v.to_string();
                }
                "word" => row.word = v.parse().unwrap_or(0),
                "split" => row.split = v.to_string(),
                _ => {}
            }
        }
        rows.push(row);
    }
    rows
}

// --- building the set ----------------------------------------------------------------------

/// The sentences of the public sets: clean_<lang>.txt whole, and typos_<lang>.tsv rows as
/// "context + expected word" (sentence beginnings: the user is still typing).
fn base_sentences(eval: &Path, lang: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |s: String, out: &mut Vec<String>| {
        let n = s.split_whitespace().count();
        if (4..=24).contains(&n) && !s.contains('\t') && seen.insert(s.clone()) {
            out.push(s);
        }
    };
    if let Ok(text) = std::fs::read_to_string(eval.join(format!("clean_{lang}.txt"))) {
        for s in sentences(&text) {
            push(s, &mut out);
        }
    }
    if let Ok(text) = std::fs::read_to_string(eval.join(format!("typos_{lang}.tsv"))) {
        for row in engine::eval::parse_rows(&text) {
            if row.before.trim().is_empty() || !matches!(row.kind.as_str(), "typo" | "accent") {
                continue;
            }
            let glue = if row.before.ends_with(['\'', '’']) { "" } else { " " };
            let tail = if row.boundary == ' ' || row.boundary == '\n' { String::new() } else { row.boundary.to_string() };
            // (only the last sentence of the context: the rows before it are other sentences)
            if let Some(last) = sentences(&format!("{}{glue}{}{tail}", row.before.trim(), row.expected)).pop() {
                push(last, &mut out);
            }
        }
    }
    out
}

fn build(args: &Args, data: &DataSet) -> std::io::Result<()> {
    let eval = args.root.join("data").join("eval");
    let table = Confusions::shipped();
    let lx = &data.lexicon;
    let known = |w: &str| lx.lookup_str(w).is_some();
    let english = |w: &str| lx.lookup_str(w).is_some_and(|id| lx.lang(id) & engine::lexicon::LANG_EN != 0 && lx.fpm_en(id) >= 1.0);
    let french = |w: &str| lx.lookup_str(w).is_some_and(|id| lx.lang(id) & engine::lexicon::LANG_FR != 0);
    let lex = Lexicon { known: &known, english: &english, french: &french };
    for (lang_name, lang) in [("en", Lang::En), ("fr", Lang::Fr)] {
        let mut rng = Rng::new(args.seed ^ lang_name.as_bytes()[0] as u64);
        let base = base_sentences(&eval, lang_name);
        let mut by_type: BTreeMap<ErrorType, Vec<(usize, Site)>> = BTreeMap::new();
        for (si, s) in base.iter().enumerate() {
            // one site per type and sentence, drawn at random among the sentence's sites
            let mut all = sites(s, lang, &table, &lex, &mut rng);
            rng.shuffle(&mut all);
            let mut taken = HashSet::new();
            for site in all {
                if taken.insert(site.kind) {
                    by_type.entry(site.kind).or_default().push((si, site));
                }
            }
        }
        let mut rows: Vec<(String, String, String, usize, usize)> = Vec::new(); // (type, typed, clean, word, sentence)
        for (si, s) in base.iter().enumerate() {
            rows.push(("clean".to_string(), s.clone(), s.clone(), 0, si));
        }
        for (kind, list) in by_type.iter_mut() {
            rng.shuffle(list);
            for (si, site) in list.iter().take(args.per_type) {
                rows.push((kind.name().to_string(), with_word(&base[*si], site.word, &site.typed), base[*si].clone(), site.word, *si));
            }
        }
        let mut out = String::from(HEADER);
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for (n, (kind, typed, clean, word, si)) in rows.iter().enumerate() {
            // (thresholds are set on dev, numbers are reported on test; a sentence and all its
            // error rows are on one side)
            let split = if si % 2 == 0 { "dev" } else { "test" };
            let _ = writeln!(out, "id=s{lang_name}-{:04};lang={lang_name};type={kind};word={word};split={split}\t{typed}\t{clean}", n + 1);
            *counts.entry(kind.clone()).or_default() += 1;
        }
        let path = eval.join(format!("sentence_{lang_name}.tsv"));
        std::fs::write(&path, out)?;
        println!("{}: {} rows from {} sentences: {:?}", path.display(), rows.len(), base.len(), counts);

        // the grammar set: its own file and its own random draws, so the rows above never move
        let families = Families::shipped();
        let en_fpm = |w: &str| lx.lookup_str(w).filter(|&id| lx.lang(id) & engine::lexicon::LANG_EN != 0).map(|id| lx.fpm_en(id));
        let fr_fpm = |w: &str| lx.lookup_str(w).filter(|&id| lx.lang(id) & engine::lexicon::LANG_FR != 0).map(|id| lx.fpm_fr(id));
        let glex = GrammarLex { en: &en_fpm, fr: &fr_fpm };
        let mut rng = Rng::new(args.seed ^ 0x6772_616d ^ lang_name.as_bytes()[0] as u64);
        let mut by_type: BTreeMap<ErrorType, Vec<(usize, Site)>> = BTreeMap::new();
        for (si, s) in base.iter().enumerate() {
            let mut all = grammar_sites(s, lang, &families, &glex, &mut rng);
            rng.shuffle(&mut all);
            let mut taken = HashSet::new();
            for site in all {
                if taken.insert(site.kind) {
                    by_type.entry(site.kind).or_default().push((si, site));
                }
            }
        }
        let mut out = String::from(GRAMMAR_HEADER);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let mut n = 0;
        for (kind, list) in by_type.iter_mut() {
            rng.shuffle(list);
            for (si, site) in list.iter().take(args.per_type) {
                n += 1;
                let split = if si % 2 == 0 { "dev" } else { "test" };
                let _ = writeln!(out, "id=g{lang_name}-{n:04};lang={lang_name};type={};word={};split={split}\t{}\t{}", kind.name(), site.word, with_word(&base[*si], site.word, &site.typed), base[*si]);
                *counts.entry(kind.name()).or_default() += 1;
            }
        }
        let path = eval.join(format!("grammar_{lang_name}.tsv"));
        std::fs::write(&path, out)?;
        println!("{}: {n} rows: {:?}", path.display(), counts);
    }
    std::fs::write(eval.join("sentence_ATTRIBUTION.md"), ATTRIBUTION)?;
    Ok(())
}

// --- running it ----------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct TypeStats {
    rows: usize,
    /// rows that came out exactly as intended: the mistake fixed, nothing else touched
    exact: usize,
    engine_fixed: usize,
    look_fixed: usize,
    /// the wrong word ended as a third thing, by the engine / by the second look
    wrong_engine: usize,
    wrong_look: usize,
    /// the engine had it right and the second look changed it
    broken: usize,
}

#[derive(Clone, Debug, Default)]
struct Totals {
    clean_words: usize,
    /// words the engine changed only once the next word was typed (read-ahead)
    read_ahead: usize,
    engine_false: usize,
    look_false: usize,
    /// those of `look_false` that repair a mistake of the source text (the reviewed list)
    look_false_accepted: usize,
    /// (clean words, second-look false changes) per suite and language
    by_lang: BTreeMap<(&'static str, Lang), (usize, usize)>,
    /// second-look changes by kind: (fixes of the injected error, false or wrong changes)
    by_kind: BTreeMap<&'static str, (usize, usize)>,
    capitals_touched: usize,
    capital_words: usize,
    /// every word that ended different from what was typed (engine and second look together):
    /// a word made right, a mistake made into another wrong word, a right word made wrong;
    /// and changes of capitals only, right or not
    word_right: usize,
    word_wrong: usize,
    word_false: usize,
    case_right: usize,
    case_false: usize,
    /// the right words made wrong, typed -> got (lowercase), each pair once
    false_distinct: HashSet<(String, String)>,
    /// mistakes left or made wrong: how many, and how many had the right word among the
    /// candidates (the engine's or the second look's): a choice problem, not a missing one
    missed: usize,
    gold_offered: usize,
    looks: usize,
    /// Looks skipped by the word-pair screen.
    screened: usize,
    look_tokens: usize,
    boundaries: usize,
    /// milliseconds of each `review` call that asked the model
    decision_ms: Vec<f64>,
    review_ms_total: f64,
}

struct Typed {
    /// The sentence after the engine alone, and after engine + second look, token by token.
    engine_only: Vec<String>,
    finals: Vec<String>,
    fixes: Vec<Fix>,
}

fn apply(text: &mut String, fixes: &[Fix]) {
    for f in fixes.iter().rev() {
        text.replace_range(f.start..f.end, &f.to);
    }
}

/// Type `sentence` token by token: engine at each boundary, then the second look.
fn type_sentence(engine: &Engine, reviewer: &mut Reviewer<AnyLm>, sentence: &str, lang: Lang, use_llm: bool, read_ahead: bool, read_ahead_switch: bool, totals: &mut Totals, log: &mut Option<(String, &Row)>) -> Typed {
    let p_fr = if lang == Lang::Fr { 0.7 } else { 0.3 };
    let env = Env { p_fr_prior: Some(p_fr), ..Env::default() };
    let tokens: Vec<&str> = sentence.split_whitespace().collect();
    let mut buffer = String::new();
    let mut engine_only: Vec<String> = Vec::with_capacity(tokens.len());
    let mut fixes_all = Vec::new();
    // (where each word starts in the buffer, for the read-ahead)
    let mut starts: Vec<usize> = Vec::with_capacity(tokens.len());
    for (k, tok) in tokens.iter().enumerate() {
        starts.push(buffer.len());
        let mut ctx = Context::new(&buffer, tok);
        ctx.p_fr_prior = Some(p_fr);
        ctx.stats = Some(TypingStats { backspaces: 0, max_pause_ms: 0 });
        let word = match engine.decide(&ctx) {
            // (a split would change the word count; the bench keeps one token per typed word)
            Decision::Replace { text, .. } if !text.contains(char::is_whitespace) => text,
            _ => tok.to_string(),
        };
        engine_only.push(word.clone());
        buffer.push_str(&word);
        totals.boundaries += 1;
        // read-ahead: the word before, as typed, decided again now that this one is done; it
        // changes when the answer differs from what stands there (left as typed, or corrected
        // to another word: `ofr kids` -> for)
        let current = engine_only.get(k.wrapping_sub(1)).cloned().unwrap_or_default();
        // (`get`: a fix of the second look may have moved the text since the word was placed)
        if read_ahead && k >= 1 && buffer.get(starts[k - 1]..starts[k]).is_some_and(|w| w.trim_end() == current) {
            let after = format!("{} ", &buffer[starts[k]..]);
            let mut ctx = Context::new(&buffer[..starts[k - 1]], tokens[k - 1]);
            ctx.p_fr_prior = Some(p_fr);
            ctx.stats = Some(TypingStats { backspaces: 0, max_pause_ms: 0 });
            ctx.after = &after;
            let new = match engine.decide(&ctx) {
                Decision::Replace { text, .. } if !text.contains(char::is_whitespace) => text,
                _ => tokens[k - 1].to_string(),
            };
            // (a corrected word goes back to what was typed only by the user's hand)
            let changes = new.to_lowercase() != current.to_lowercase() && (current == tokens[k - 1] || (new != tokens[k - 1] && read_ahead_switch));
            if changes {
                let delta = new.len() as isize - current.len() as isize;
                buffer.replace_range(starts[k - 1]..starts[k - 1] + current.len(), &new);
                starts[k] = (starts[k] as isize + delta) as usize;
                engine_only[k - 1] = new;
                totals.read_ahead += 1;
            }
        }
        if use_llm {
            let t = Instant::now();
            let fixes = reviewer.review(engine, &buffer, &env, k + 1 == tokens.len());
            let ms = t.elapsed().as_secs_f64() * 1e3;
            totals.review_ms_total += ms;
            totals.screened += std::mem::take(&mut reviewer.screened);
            if !reviewer.looks.is_empty() {
                totals.decision_ms.push(ms);
                totals.looks += reviewer.looks.len();
                totals.look_tokens += reviewer.looks.iter().map(|l| l.tokens).sum::<usize>();
            }
            if let Some((out, row)) = log.as_mut() {
                let clean: Vec<&str> = row.clean.split_whitespace().collect();
                for l in &reviewer.looks {
                    let gold = clean.get(l.word_index).map_or("", |g| split(g).first().map_or("", |w| w.core(g)));
                    let cands: Vec<String> = l.candidates.iter().zip(&l.scores).zip(&l.own).map(|((c, s), o)| format!("{}:{}:{:.2}:{:.3}:{:.3}", c.to, c.kind.name(), c.cost, s, o)).collect();
                    // (more for offline study: the typed word's own score and token count, each
                    // candidate's token count, and the English frequencies per million)
                    let lx = &engine.data().lexicon;
                    let fpm = |w: &str| lx.lookup_str(&w.to_lowercase()).map_or(-1.0, |id| lx.fpm_en(id));
                    let ntok: Vec<String> = l.ntok.iter().map(|n| n.to_string()).collect();
                    let fpms: Vec<String> = l.candidates.iter().map(|c| format!("{:.2}", fpm(&c.to))).collect();
                    let _ = writeln!(out, "{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{}\t{}\t{:.3}\t{}\t{}\t{:.2}\t{}", row.id, row.type_name, row.word, l.word_index, l.typed, gold, l.protect, l.typed_score, cands.join("|"), l.chosen.map_or(-1, |c| c as i32), l.typed_own, l.typed_ntok, ntok.join("|"), fpm(&l.typed), fpms.join("|"));
                    if l.closed.is_some() || l.second.is_some() {
                        let show = |v: Option<f32>| v.map_or("-".to_string(), |x| format!("{x:.3}"));
                        let _ = writeln!(out, "#checks\t{}\t{}\t{}", l.first_choice.map_or(-1, |c| c as i32), show(l.closed), show(l.second));
                    }
                }
            }
            apply(&mut buffer, &fixes);
            fixes_all.extend(fixes);
        }
        buffer.push(' ');
    }
    let finals: Vec<String> = buffer.split_whitespace().map(|s| s.to_string()).collect();
    Typed { engine_only, finals, fixes: fixes_all }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn has_capital(s: &str) -> bool {
    s.chars().any(|c| c.is_uppercase())
}

fn run(args: &Args, engine: &Engine, reviewer: &mut Reviewer<AnyLm>) {
    let eval = args.root.join("data").join("eval");
    let mut rows = Vec::new();
    // a file of text taken as right (the user's own writing): every change is a false change.
    // Counts only: nothing of the text is printed or logged.
    let private = args.clean_file.is_some();
    if let Some(path) = &args.clean_file {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("sent-eval: {}: {e}", path.display());
            std::process::exit(1)
        });
        let lang = if args.lang.as_deref() == Some("fr") { Lang::Fr } else { Lang::En };
        for (n, s) in sentences(&text).into_iter().enumerate() {
            rows.push(Row { id: format!("file-{n}"), lang, kind: None, word: 0, split: args.split.clone(), typed: s.clone(), clean: s, suite: "file", type_name: "clean".to_string() });
        }
    }
    for lang in ["en", "fr"] {
        if private || args.lang.as_deref().is_some_and(|l| l != lang) {
            continue;
        }
        for suite in ["sentence", "grammar", "web", "web-private", "held"] {
            // ("all" is the M3 sets; the web sets are asked for by name)
            if !(args.suite == suite || (args.suite == "all" && matches!(suite, "sentence" | "grammar"))) {
                continue;
            }
            let path = match suite {
                "web" => eval.join(format!("web_{lang}.tsv")),
                "web-private" => args.root.join("data").join("eval-private").join(format!("web_{lang}.tsv")),
                // (tools/eval/build_held.py: 20,000 clean sentences none of the counts saw)
                "held" => args.root.join("data").join("eval-private").join(format!("held_{lang}.tsv")),
                _ => eval.join(format!("{suite}_{lang}.tsv")),
            };
            if (suite.starts_with("web") || suite == "held") && !path.exists() {
                continue; // (English only for now)
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => rows.extend(parse_rows(&text, suite)),
                Err(e) => {
                    eprintln!("sent-eval: {suite}_{lang}.tsv: {e} (run sent-eval --build first)");
                    std::process::exit(1);
                }
            }
        }
    }
    rows.retain(|r| (args.split == "all" || r.split == args.split) && args.kind.as_deref().is_none_or(|k| r.type_name == k));
    if let Some(path) = &args.ids {
        let ids: HashSet<String> = std::fs::read_to_string(path).unwrap_or_default().lines().map(|l| l.trim().to_string()).collect();
        rows.retain(|r| ids.contains(&r.id));
    }
    rows.truncate(args.limit);
    // `from<TAB>to<TAB>words of the sentence`: a change the test set counts as false because its
    // source text has the mistake (`these supplement`, `on a island`). Reviewed by hand; the
    // count of false changes stays whole, these are only told apart.
    let accepted_path = args.accepted.clone().unwrap_or_else(|| eval.join("web_en_accepted.tsv"));
    let accepted: Vec<(String, String, String)> = std::fs::read_to_string(&accepted_path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 3).then(|| (f[0].to_string(), f[1].to_string(), f[2].to_string()))
        })
        .collect();
    let use_llm = !args.no_llm;
    let mut per_type: BTreeMap<(Lang, String), TypeStats> = BTreeMap::new();
    let mut totals = Totals::default();
    let mut log_text = String::from("row\ttype\terror_word\tword\ttyped\tgold\tprotect\ttyped_score\tcandidates(to:kind:cost:score:own)\tchosen\ttyped_own\ttyped_ntok\tntok\ttyped_fpm\tfpm\n");
    let mut false_dump: Vec<String> = Vec::new();
    let mut look_dump: Vec<String> = Vec::new();
    let mut miss_dump: Vec<String> = Vec::new();
    let t0 = Instant::now();
    for (n, row) in rows.iter().enumerate() {
        if let AnyLm::Llama(l) = reviewer.lm_mut() {
            // each row is its own document
            l.reset();
        }
        let mut log = args.log.as_ref().filter(|_| !private).map(|_| (String::new(), row));
        let typed = type_sentence(engine, reviewer, &row.typed, row.lang, use_llm, !args.no_read_ahead, !args.no_switch, &mut totals, &mut log);
        if let Some((text, _)) = log {
            log_text.push_str(&text);
        }
        // (the sources mix ' and ’; a repair with either is the repair)
        let straight = |s: &str| s.replace('’', "'");
        let clean_text = straight(&row.clean);
        let clean: Vec<&str> = clean_text.split_whitespace().collect();
        let raw: Vec<&str> = row.typed.split_whitespace().collect();
        let mut typed = typed;
        for w in typed.finals.iter_mut().chain(typed.engine_only.iter_mut()) {
            *w = straight(w);
        }
        if typed.finals.len() != clean.len() {
            eprintln!("sent-eval: a row lost its word count, skipped");
            continue;
        }
        let stats = per_type.entry((row.lang, row.type_name.clone())).or_default();
        stats.rows += 1;
        // Casing the app does on purpose is no error: a capital at a sentence start, `i` -> `I`,
        // a correctly typed name given its capital (`wikipedia` -> `Wikipedia`). A fix that
        // comes out capitalised mid-sentence (`wiill` -> `Will`) is one.
        let casing_ok = |i: usize, got: &str, want: &str| {
            let starts = i == 0 || clean[i - 1].ends_with(['.', '!', '?', ':']);
            let bare = want.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
            got.to_lowercase() == want.to_lowercase() && (starts || bare == "i" || bare.starts_with("i'") || raw[i] == want)
        };
        if typed.finals.iter().zip(&clean).enumerate().all(|(i, (a, b))| a == b || casing_ok(i, a, b)) {
            stats.exact += 1;
        }
        for i in 0..clean.len() {
            let is_error = row.type_name != "clean" && i == row.word;
            let raw_s = straight(raw[i]);
            let fin = &typed.finals[i];
            let ok = *fin == clean[i] || casing_ok(i, fin, clean[i]);
            if *fin != raw_s {
                if fin.to_lowercase() == raw_s.to_lowercase() {
                    if ok { totals.case_right += 1 } else { totals.case_false += 1 }
                } else if ok {
                    totals.word_right += 1;
                } else if is_error {
                    totals.word_wrong += 1;
                } else {
                    totals.word_false += 1;
                    totals.false_distinct.insert((raw_s.to_lowercase(), fin.to_lowercase()));
                }
            }
            if is_error && !ok {
                totals.missed += 1;
                let core = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').to_lowercase();
                let gold = core(clean[i]);
                let before: String = typed.engine_only[..i].iter().map(|w| format!("{w} ")).collect();
                let after: String = raw[i + 1..].iter().map(|w| format!("{w} ")).collect();
                let mut ctx = Context::new(&before, raw[i]);
                ctx.after = &after;
                let (_, trace) = engine.explain(&ctx);
                let env = Env { p_fr_prior: Some(if row.lang == Lang::Fr { 0.7 } else { 0.3 }), ..Env::default() };
                let text = format!("{before}{}{}{after}", raw[i], if after.is_empty() { "" } else { " " });
                let offered = trace.candidates.iter().any(|(c, ..)| core(c) == gold) || reviewer.candidates_for(engine, &text, i, &env).iter().any(|c| core(c) == gold);
                if offered {
                    totals.gold_offered += 1;
                }
            }
            let by_look = typed.fixes.iter().any(|f| f.word_index == i);
            if let Some(f) = typed.fixes.iter().rfind(|f| f.word_index == i) {
                let tally = totals.by_kind.entry(f.kind.name()).or_default();
                if typed.finals[i] == clean[i] { tally.0 += 1 } else { tally.1 += 1 }
                if args.dump_look && !private {
                    look_dump.push(format!("  LOOK {} {} {}#{} [{}] {} -> {} (want {}) | {}", f.kind.name(), if typed.finals[i] == clean[i] { "right" } else { "wrong" }, row.id, i, stats_name(row), typed.engine_only[i], typed.finals[i], clean[i], typed.engine_only.join(" ")));
                }
            }
            if is_error {
                if typed.finals[i] == clean[i] {
                    if typed.engine_only[i] == clean[i] { stats.engine_fixed += 1 } else { stats.look_fixed += 1 }
                } else if typed.engine_only[i] == clean[i] {
                    stats.broken += 1;
                } else if typed.finals[i] != straight(raw[i]) {
                    if by_look { stats.wrong_look += 1 } else { stats.wrong_engine += 1 }
                    false_dump.push(format!("  {} wrong fix by {} [{}] {} -> {} (want {}) | {}", row.id, if by_look { "the second look" } else { "the engine" }, stats_name(row), raw[i], typed.finals[i], clean[i], row.typed));
                } else {
                    // (why the engine left it: its verdict at that boundary)
                    let before: String = typed.engine_only[..i].iter().map(|w| format!("{w} ")).collect();
                    let (_, trace) = engine.explain(&Context::new(&before, raw[i]));
                    let why = trace.verdict.map_or_else(|| "rule".to_string(), |v| format!("{v:?}"));
                    miss_dump.push(format!("  {} [{}] {} stays (want {}) {{{why}}} | {}", row.id, stats_name(row), raw[i], clean[i], row.typed));
                }
            } else {
                totals.clean_words += 1;
                totals.by_lang.entry((row.suite, row.lang)).or_default().0 += 1;
                if typed.engine_only[i] != clean[i] {
                    totals.engine_false += 1;
                    let casing = if typed.engine_only[i].to_lowercase() == clean[i].to_lowercase() { " (casing)" } else { "" };
                    false_dump.push(format!("  {} false change by the engine{casing} [{}] {} -> {} | {}", row.id, stats_name(row), raw[i], typed.engine_only[i], row.typed));
                }
                if by_look && typed.finals[i] != clean[i] {
                    totals.look_false += 1;
                    totals.by_lang.entry((row.suite, row.lang)).or_default().1 += 1;
                    let core = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
                    let is_accepted = accepted.iter().any(|(from, to, part)| *from == core(clean[i]) && *to == core(&typed.finals[i]) && row.clean.contains(part.as_str()));
                    if is_accepted {
                        totals.look_false_accepted += 1;
                    }
                    false_dump.push(format!("  {} false change [{}] {} -> {}{} | {}", row.id, stats_name(row), raw[i], typed.finals[i], if is_accepted { " (repairs the source text)" } else { "" }, row.typed));
                }
            }
            // a capital where no sentence starts: a name, never to be touched
            let mid = i > 0 && !split(raw[i - 1]).first().is_some_and(|w| w.ends_sentence);
            if mid && has_capital(raw[i]) {
                totals.capital_words += 1;
                if by_look {
                    totals.capitals_touched += 1;
                    false_dump.push(format!("  {} CAPITAL touched {} -> {} | {}", row.id, raw[i], typed.finals[i], row.typed));
                }
            }
        }
        if (n + 1) % 200 == 0 {
            eprintln!("sent-eval: {} / {} rows, {:.0} s", n + 1, rows.len(), t0.elapsed().as_secs_f64());
        }
    }
    if let Some(path) = &args.log
        && let Err(e) = std::fs::write(path, log_text)
    {
        eprintln!("sent-eval: cannot write {}: {e}", path.display());
    }

    println!("sent-eval: split {}, {} rows, {:.0} s, model {}", args.split, rows.len(), t0.elapsed().as_secs_f64(), if use_llm { "on" } else { "off (engine alone)" });
    println!();
    println!("{:<4} {:<14} {:>5} {:>12} {:>12} {:>9} {:>9} {:>9} {:>7} {:>8}", "lang", "error type", "rows", "engine fixed", "+second look", "total", "wrong:eng", "wrong:2nd", "broken", "exact");
    for ((lang, kind), s) in &per_type {
        if kind == "clean" {
            continue;
        }
        let pct = |n: usize| if s.rows == 0 { 0.0 } else { n as f64 * 100.0 / s.rows as f64 };
        println!(
            "{:<4} {:<14} {:>5} {:>6} {:>4.0}% {:>6} {:>4.0}% {:>8.1}% {:>9} {:>9} {:>7} {:>7.1}%",
            if *lang == Lang::Fr { "fr" } else { "en" },
            kind,
            s.rows,
            s.engine_fixed,
            pct(s.engine_fixed),
            s.look_fixed,
            pct(s.look_fixed),
            pct(s.engine_fixed + s.look_fixed),
            s.wrong_engine,
            s.wrong_look,
            s.broken,
            pct(s.exact)
        );
    }
    println!();
    // whole sentences: the measure of the web suite (the mistake fixed and nothing else touched;
    // a clean row untouched). Real-word slips are reported apart: no spelling check sees them.
    let sum = |f: &dyn Fn(&str) -> bool| per_type.iter().filter(|((_, k), _)| f(k)).fold((0, 0), |(e, r), (_, s)| (e + s.exact, r + s.rows));
    let pc = |(e, r): (usize, usize)| if r == 0 { 0.0 } else { e as f64 * 100.0 / r as f64 };
    let clean = sum(&|k| k == "clean");
    let errors = sum(&|k| k != "clean" && k != "realword");
    let scored = sum(&|k| k != "realword");
    let realword = sum(&|k| k == "realword");
    println!("sentences exactly right: {:.1}% ({}/{}) = clean rows untouched {:.1}% ({}/{}), rows with a mistake fixed cleanly {:.1}% ({}/{}); real-word slips apart {:.1}% ({}/{})", pc(scored), scored.0, scored.1, pc(clean), clean.0, clean.1, pc(errors), errors.0, errors.1, pc(realword), realword.0, realword.1);
    let per_k = |n: usize| if totals.clean_words == 0 { 0.0 } else { n as f64 * 1000.0 / totals.clean_words as f64 };
    println!("clean words {} (every word but the injected error): engine false changes {} ({:.2}/1k), second look false changes {} ({:.2}/1k), of which {} repair a mistake of the source text (reviewed list), {} do not", totals.clean_words, totals.engine_false, per_k(totals.engine_false), totals.look_false, per_k(totals.look_false), totals.look_false_accepted, totals.look_false - totals.look_false_accepted);
    println!("read-ahead: {} words changed once the next word was typed", totals.read_ahead);
    let changed = totals.word_right + totals.word_wrong + totals.word_false;
    let pc2 = |n: usize, d: usize| if d == 0 { 0.0 } else { n as f64 * 100.0 / d as f64 };
    println!(
        "words changed (engine + second look, capitals apart): {changed}: right {} ({:.1}% precision), a mistake made into another wrong word {}, a right word made wrong {} ({} distinct, {:.2}/1k clean words); capitals only: {} right, {} not",
        totals.word_right,
        pc2(totals.word_right, changed),
        totals.word_wrong,
        totals.word_false,
        totals.false_distinct.len(),
        per_k(totals.word_false),
        totals.case_right,
        totals.case_false
    );
    println!("mistakes not made right: {}, the right word among the candidates for {} ({:.0}%: a choice problem; the rest: never proposed)", totals.missed, totals.gold_offered, pc2(totals.gold_offered, totals.missed));
    for ((suite, lang), (words, falses)) in &totals.by_lang {
        println!("  {suite} set, {}: {} clean words, second look false changes {} ({:.2}/1k)", if *lang == Lang::Fr { "fr" } else { "en" }, words, falses, if *words == 0 { 0.0 } else { *falses as f64 * 1000.0 / *words as f64 });
    }
    let kinds: Vec<String> = totals.by_kind.iter().map(|(k, (good, bad))| format!("{k} {good} right / {bad} wrong")).collect();
    println!("second look changes by kind: {}", kinds.join(", "));
    println!("words with a capital inside a sentence: {}, touched by the second look: {}", totals.capital_words, totals.capitals_touched);
    if totals.screened > 0 {
        println!("looks skipped by the word-pair screen: {}", totals.screened);
    }
    let mut ms = totals.decision_ms.clone();
    ms.sort_by(|a, b| a.total_cmp(b));
    println!(
        "boundaries {}, of which the model was asked at {} ({:.1} %): {} looks, {:.1} tokens per look; latency per asked boundary p50 {:.1} ms, p90 {:.1} ms, p99 {:.1} ms, max {:.1} ms; mean over all boundaries {:.2} ms",
        totals.boundaries,
        ms.len(),
        if totals.boundaries == 0 { 0.0 } else { ms.len() as f64 * 100.0 / totals.boundaries as f64 },
        totals.looks,
        if totals.looks == 0 { 0.0 } else { totals.look_tokens as f64 / totals.looks as f64 },
        percentile(&ms, 0.5),
        percentile(&ms, 0.9),
        percentile(&ms, 0.99),
        ms.last().copied().unwrap_or(0.0),
        if totals.boundaries == 0 { 0.0 } else { totals.review_ms_total / totals.boundaries as f64 }
    );
    if let AnyLm::Llama(l) = reviewer.lm() {
        println!("model time: {:.1} s in llama_decode ({} tokens), {:.1} s turning logits into log-probabilities", l.decode_s, l.decoded_tokens, l.logprob_s);
    }
    if private {
        return;
    }
    if args.dump_look {
        println!("\nsecond look changes ({}):", look_dump.len());
        for l in &look_dump {
            println!("{l}");
        }
    }
    if args.dump_false > 0 {
        println!("\nfalse and wrong changes ({} of {}):", args.dump_false.min(false_dump.len()), false_dump.len());
        for l in false_dump.iter().take(args.dump_false) {
            println!("{l}");
        }
    }
    if args.dump_misses > 0 {
        println!("\nmisses ({} of {}):", args.dump_misses.min(miss_dump.len()), miss_dump.len());
        for l in miss_dump.iter().take(args.dump_misses) {
            println!("{l}");
        }
    }
}

fn stats_name(row: &Row) -> &str {
    &row.type_name
}

fn explain(args: &Args, engine: &Engine, reviewer: &mut Reviewer<AnyLm>, text: &str) {
    let p_fr = if args.lang.as_deref() == Some("fr") { 0.7 } else { 0.3 };
    let env = Env { p_fr_prior: Some(p_fr), ..Env::default() };
    let t = Instant::now();
    let fixes = reviewer.review_all(engine, text, &env);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    for l in &reviewer.looks {
        let cands: Vec<String> = l.candidates.iter().zip(&l.scores).enumerate().map(|(i, (c, s))| format!("{}{} [{} cost {:.1}] {:+.2} (own {:+.2})", if l.chosen == Some(i) { "*" } else { "" }, c.to, c.kind.name(), c.cost, s - l.typed_score, l.own.get(i).copied().unwrap_or(0.0))).collect();
        println!("word {} {:?} (typed {:.2}, protect {:.2}): {}", l.word_index, l.typed, l.typed_score, l.protect, cands.join(", "));
    }
    let skipped: Vec<String> = reviewer.skips.iter().map(|(i, why)| format!("{i}: {why:?}")).collect();
    println!("no look: {}", skipped.join(", "));
    let mut fixed = text.to_string();
    apply(&mut fixed, &fixes);
    println!("{} fixes in {ms:.1} ms: {fixed}", fixes.len());
    for f in &fixes {
        println!("  word {} {} -> {} ({}, +{:.1})", f.word_index, f.from, f.to, f.kind.name(), f.margin);
    }
}

/// `--forms "word word"`: the inflection family of each word, with frequencies per million.
fn forms(args: &Args, data: &DataSet) {
    let lx = &data.lexicon;
    let cfg = Config::default().candidates;
    let families = Families::shipped();
    let french = args.lang.as_deref() == Some("fr");
    for w in &args.forms {
        let fpm = |f: &str| lx.lookup_str(f).filter(|&id| lx.lang(id) & if french { engine::lexicon::LANG_FR } else { engine::lexicon::LANG_EN } != 0).map(|id| if french { lx.fpm_fr(id) } else { lx.fpm_en(id) });
        let members = if french { families.french(w, &fpm, cfg.family_min_fpm_fr) } else { families.english(w, &fpm, cfg.family_min_fpm) };
        let tail = |f: &str| f.rsplit('\'').next().unwrap_or("").to_string();
        let list: Vec<String> = members.iter().map(|m| format!("{} [{} {:.1}]", m.to, m.kind.name(), fpm(&tail(&m.to)).unwrap_or(0.0))).collect();
        println!("{w} ({:.1}): {}", fpm(&tail(w)).unwrap_or(-1.0), list.join(", "));
    }
}

fn main() {
    let args = parse_args();
    let data = match DataSet::load(&args.bin.clone().unwrap_or_else(|| args.root.join("data").join("build").join("bin"))) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("sent-eval: {e}\n(run build-data first, or pass --root)");
            std::process::exit(1);
        }
    };
    if args.build {
        if let Err(e) = build(&args, &data) {
            eprintln!("sent-eval: {e}");
            std::process::exit(1);
        }
        return;
    }
    if !args.forms.is_empty() {
        forms(&args, &data);
        return;
    }
    // (the app's strength, Balanced unless --strength says otherwise)
    let mut params = Params::default().with_strength(args.strength);
    for (k, v) in &args.params {
        if !params.set(k, v) {
            eprintln!("sent-eval: unknown engine parameter {k}={v}");
            std::process::exit(2);
        }
    }
    let mut engine = Engine::new(data, params);
    engine.on_session_start();
    let mut cfg = Config::default();
    for (k, v) in &args.sets {
        if !cfg.set(k, *v) {
            eprintln!("sent-eval: unknown threshold {k}");
            std::process::exit(2);
        }
    }
    // (`@file`: the text of a file, for text a command line carries badly)
    let preamble = |p: &String| match p.strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("sent-eval: {path}: {e}");
            std::process::exit(2)
        }),
        None => p.clone(),
    };
    if let Some(p) = &args.preamble_en {
        cfg.preamble_en = preamble(p);
    }
    if let Some(p) = &args.preamble_fr {
        cfg.preamble_fr = preamble(p);
    }
    let lm = if args.no_llm {
        AnyLm::None(NoLm)
    } else {
        let bench = args.root.join("spikes").join("bench").join("dl");
        let mut lc = LlamaConfig::new(args.dll_dir.clone().unwrap_or_else(|| bench.join("llama-cpu").join("bin")), args.model.clone().unwrap_or_else(|| bench.join("model").join("Qwen3-0.6B-Q8_0.gguf")));
        lc.threads = args.threads;
        lc.batched = !args.sequential;
        lc.gpu_layers = args.gpu_layers;
        lc.verbose = args.verbose_llama;
        let t = Instant::now();
        match Llama::load(&lc) {
            Ok(l) => {
                eprintln!("sent-eval: model loaded in {:.0} ms ({} variants per pass)", t.elapsed().as_secs_f64() * 1e3, if l.is_batched() { "all" } else { "one" });
                AnyLm::Llama(Box::new(l))
            }
            Err(e) => {
                eprintln!("sent-eval: {e}");
                std::process::exit(1);
            }
        }
    };
    let mut reviewer = Reviewer::new(lm, cfg);
    match &args.explain {
        Some(text) => explain(&args, &engine, &mut reviewer, text),
        None => run(&args, &engine, &mut reviewer),
    }
}
