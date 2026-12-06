//! eval: runs every data/eval*/*.tsv and clean_*.txt through the engine and prints, per file and
//! overall: false corrections per 1,000 clean words, name mangling (first sighting / seen before),
//! precision and recall (overall and distance-1 words of 4+ letters), accent precision and recall,
//! latency p50 / p99 / max. Options: --json, --dump-errors N, --strength LEVEL, --param name=value, --params file.json,
//! --no-window, --tune [passes], --write-params file.json, --bin DIR, --eval DIR (repeatable).
//! Doc: docs/ENGINE.md §8.

use std::path::PathBuf;
use std::time::Instant;

use engine::eval::{Options, TestSet, default_dirs, tune, tune_random};
use engine::{DataSet, Engine, Params};

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(".");
    let mut bin = root.join("data").join("build").join("bin");
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut json = false;
    let mut dump = 0usize;
    let mut dump_misses = 0usize;
    let mut params = Params::default();
    let mut opts = Options::default();
    let mut do_tune: Option<usize> = None;
    let mut random: usize = 0;
    let mut write_params: Option<PathBuf> = None;
    let mut only: Option<String> = None;
    let mut suggest_bench = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--json" => json = true,
            "--no-window" => opts.window_from_text = false,
            // the lang tag's P(fr) prior off: the engine must find the language from the text alone
            "--no-lang-prior" => {
                opts.prior_fr = 0.5;
                opts.prior_en = 0.5;
            }
            "--dump-errors" => dump = args.next().and_then(|v| v.parse().ok()).unwrap_or(20),
            "--dump-misses" => dump_misses = args.next().and_then(|v| v.parse().ok()).unwrap_or(20),
            "--bin" => bin = PathBuf::from(args.next().unwrap_or_default()),
            "--eval" => dirs.push(PathBuf::from(args.next().unwrap_or_default())),
            "--only" => only = args.next(),
            "--suggest" => suggest_bench = true,
            "--tune" => do_tune = Some(args.next().and_then(|v| v.parse().ok()).unwrap_or(2)),
            "--random" => random = args.next().and_then(|v| v.parse().ok()).unwrap_or(200),
            "--write-params" => write_params = args.next().map(PathBuf::from),
            "--params" => {
                let path = args.next().unwrap_or_default();
                match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<Params>(&t).map_err(|e| e.to_string())) {
                    Ok(p) => params = p,
                    Err(e) => {
                        eprintln!("eval: --params {path}: {e}");
                        std::process::exit(2);
                    }
                }
            }
            "--strength" => {
                let level = match args.next().unwrap_or_default().to_ascii_lowercase().as_str() {
                    "careful" => engine::Strength::Careful,
                    "balanced" => engine::Strength::Balanced,
                    "bold" => engine::Strength::Bold,
                    other => {
                        eprintln!("eval: --strength careful|balanced|bold, not {other:?}");
                        std::process::exit(2);
                    }
                };
                params = params.clone().with_strength(level);
            }
            "--param" => {
                let kv = args.next().unwrap_or_default();
                let Some((k, v)) = kv.split_once('=') else {
                    eprintln!("eval: --param needs name=value");
                    std::process::exit(2);
                };
                if !params.set(k.trim(), v.trim()) {
                    eprintln!("eval: unknown parameter or bad value: {kv}");
                    std::process::exit(2);
                }
            }
            "-h" | "--help" => {
                println!("eval [--bin DIR] [--eval DIR]... [--suggest] [--json] [--dump-errors N] [--dump-misses N] [--strength careful|balanced|bold] [--param k=v]... [--params f.json] [--only NAME] [--no-window] [--no-lang-prior] [--tune [passes]] [--write-params f.json]");
                return;
            }
            _ => {
                eprintln!("eval: unknown argument {a}");
                std::process::exit(2);
            }
        }
    }
    if dirs.is_empty() {
        dirs = default_dirs(&root);
    }
    let t0 = Instant::now();
    let data = match DataSet::load(&bin) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("eval: {e}\n(run build-data first)");
            std::process::exit(1);
        }
    };
    let load_ms = t0.elapsed().as_secs_f64() * 1e3;
    if suggest_bench {
        run_suggest_bench(data, params, &dirs, load_ms);
        return;
    }
    let mut set = match TestSet::load(&dirs) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("eval: {e}");
            std::process::exit(1);
        }
    };
    if let Some(needle) = &only {
        set.only(needle);
    }
    if set.is_empty() {
        eprintln!("eval: no test files in {:?}", dirs);
        std::process::exit(1);
    }
    let mut engine = Engine::new(data, params);

    if let Some(passes) = do_tune {
        let grid: Vec<(&str, Vec<f64>)> = vec![
            ("tau_base", vec![0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0]),
            ("k_protect", vec![4.0, 6.0, 8.0, 10.0, 12.0, 16.0]),
            ("w_bias", vec![-3.0, -2.6, -2.2, -1.8, -1.4]),
            ("margin_runner_up", vec![0.5, 0.8, 1.1, 1.5, 2.0]),
            ("min_fpm_d1", vec![0.3, 1.0, 2.0, 5.0]),
            ("min_fpm_d2", vec![2.0, 5.0, 10.0, 20.0]),
            ("cost_first_letter", vec![0.5, 1.0, 1.5, 2.0]),
            ("cost_sub_far", vec![2.5, 3.0, 3.5, 4.0]),
            ("cost_delete", vec![1.2, 1.5, 1.8]),
            ("cost_insert", vec![1.4, 1.8, 2.2]),
            ("lambda_lm", vec![0.8, 1.0, 1.2]),
            ("log_p_unknown", vec![-18.0, -16.0, -14.0, -12.0]),
            ("w_cap_mid", vec![1.5, 2.0, 2.5, 3.0, 3.5]),
            ("w_cap_start", vec![0.0, 0.3, 0.8, 1.2, 1.6, 2.0]),
            ("w_cap_start_long", vec![0.0, 0.8, 1.5, 2.2, 3.0]),
            ("cap_long_len", vec![5.0, 6.0, 7.0]),
            ("w_confident", vec![0.4, 0.8, 1.2]),
            ("cost_d2_penalty", vec![0.5, 1.5, 2.5]),
            ("lang_sharpness", vec![1.0, 2.0, 3.0]),
            ("w_first_letter", vec![0.5, 1.0, 1.5]),
            ("w_rare_target", vec![0.5, 1.0, 1.5]),
            ("protect_no_d2", vec![0.5, 0.6, 0.7]),
            ("recase_dictionary_proper", vec![0.0, 1.0]),
            ("caps_unknown_at_sentence_start", vec![0.0, 1.0]),
        ];
        if random > 0 {
            tune_random(&mut engine, &set, &grid, random, &mut |line| eprintln!("tune: {line}"));
        }
        let tuned = tune(&mut engine, &set, &grid, passes, &mut |line| eprintln!("tune: {line}"));
        if let Some(path) = &write_params {
            match serde_json::to_string_pretty(&tuned) {
                Ok(s) => {
                    if let Err(e) = std::fs::write(path, s) {
                        eprintln!("eval: cannot write {}: {e}", path.display());
                    } else {
                        eprintln!("tune: parameters written to {}", path.display());
                    }
                }
                Err(e) => eprintln!("eval: {e}"),
            }
        }
    }

    let mut errors = Vec::new();
    opts.collect_errors = dump > 0 || dump_misses > 0 || json;
    let t1 = Instant::now();
    let (per_file, total) = set.run(&mut engine, &opts, &mut errors);
    let run_s = t1.elapsed().as_secs_f64();

    if json {
        let out = serde_json::json!({
            "load_ms": load_ms,
            "run_s": run_s,
            "window_from_text": opts.window_from_text,
            "params": engine.params(),
            "files": per_file.iter().map(|(n, m)| serde_json::json!({
                "file": n, "metrics": m,
                "fcr_per_1000": m.fcr_per_1000(), "names_first_per_1000": m.names_first_per_1000(), "names_seen_per_1000": m.names_seen_per_1000(),
                "precision": m.precision(), "recall": m.recall(), "recall_d1_4": m.recall_d1_4(),
                "accent_precision": m.accent_precision(), "accent_recall": m.accent_recall(),
            })).collect::<Vec<_>>(),
            "overall": {
                "metrics": total,
                "fcr_per_1000": total.fcr_per_1000(), "names_first_per_1000": total.names_first_per_1000(), "names_seen_per_1000": total.names_seen_per_1000(),
                "precision": total.precision(), "recall": total.recall(), "recall_d1_4": total.recall_d1_4(),
                "accent_precision": total.accent_precision(), "accent_recall": total.accent_recall(),
                "meets_targets": total.meets_targets(),
            },
            "errors": errors.iter().filter(|e| !e.missed).take(if dump == 0 { 200 } else { dump }).collect::<Vec<_>>(),
            "misses": errors.iter().filter(|e| e.missed).take(if dump_misses == 0 { 200 } else { dump_misses }).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
        return;
    }

    println!("eval: data loaded in {load_ms:.1} ms, {} files run in {run_s:.2} s (window from text: {})", per_file.len(), opts.window_from_text);
    println!();
    println!("{:<36} {:>6} {:>7} {:>8} {:>8} {:>6} {:>6} {:>7} {:>6} {:>6} {:>7} {:>7} {:>7}", "file", "rows", "FCR/1k", "nm1st/1k", "nmSeen", "prec", "recall", "rec-d1", "accP", "accR", "p50µs", "p99µs", "maxµs");
    for (name, m) in per_file.iter().chain(std::iter::once(&("OVERALL".to_string(), total.clone()))) {
        println!(
            "{:<36} {:>6} {:>7.2} {:>8.1} {:>8} {:>6.3} {:>6.3} {:>7.3} {:>6.3} {:>6.3} {:>7.1} {:>7.1} {:>7.1}",
            name,
            m.rows,
            m.fcr_per_1000(),
            m.names_first_per_1000(),
            format!("{}/{}", m.names_seen_mangled, m.names_seen),
            m.precision(),
            m.recall(),
            m.recall_d1_4(),
            m.accent_precision(),
            m.accent_recall(),
            m.p50_us,
            m.p99_us,
            m.max_us
        );
    }
    println!();
    println!(
        "overall: clean words {} (false {} of which casing {}), names first {}/{}, seen {}/{}, gold {} fixed {}, d1(4+) {} fixed {}, changed {} right {}",
        total.clean_words, total.false_corrections, total.false_casing_changes, total.names_first_mangled, total.names_first, total.names_seen_mangled, total.names_seen, total.gold, total.gold_fixed, total.gold_d1_4, total.gold_d1_4_fixed, total.changed, total.changed_right
    );
    println!(
        "apart: near-word names {}/{} mangled ({:.1}/1k; 02 §4.2's unsolvable case), realword rows {} (changed {}, to the gold {})",
        total.names_near_mangled, total.names_near, total.names_near_per_1000(), total.realword, total.realword_changed, total.realword_fixed
    );
    println!("targets (FCR <= 1, seen names 0, first names <= 5/1k, precision >= 97%, recall d1(4+) >= 70%): {}", if total.meets_targets() { "MET" } else { "not met" });
    let wrong: Vec<_> = errors.iter().filter(|e| !e.missed).collect();
    let missed: Vec<_> = errors.iter().filter(|e| e.missed).collect();
    if dump_misses > 0 {
        println!();
        println!("misses ({} of {}):", dump_misses.min(missed.len()), missed.len());
        for e in missed.iter().take(dump_misses) {
            let cands: Vec<String> = e.trace.candidates.iter().take(30).map(|(w, d, g, s)| format!("{w}(d{d} {g:+.1} {s:?})")).collect();
            println!(
                "  {} {} | …{} [{}] stays (want {}) kind={} gate={:?} known={} p_fr={:.2} protect={:.2} tau={:.1} verdict={:?} cands={}",
                e.file,
                e.id,
                e.before.chars().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                e.typed,
                e.expected,
                e.kind,
                e.trace.gate,
                e.trace.known,
                e.trace.p_fr,
                e.trace.protect,
                e.trace.tau,
                e.trace.verdict,
                cands.join(" ")
            );
        }
    }
    if dump > 0 {
        println!();
        println!("wrong changes ({} of {}):", dump.min(wrong.len()), wrong.len());
        for e in wrong.iter().take(dump) {
            let cands: Vec<String> = e.trace.candidates.iter().take(30).map(|(w, d, g, s)| format!("{w}(d{d} {g:+.1} {s:?})")).collect();
            println!(
                "  {} {} | …{} [{}] -> {} (want {}) kind={} gate={:?} known={} start={} p_fr={:.2} protect={:.2} tau={:.1} verdict={:?} cands={}",
                e.file,
                e.id,
                e.before.chars().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                e.typed,
                e.got,
                e.expected,
                e.kind,
                e.trace.gate,
                e.trace.known,
                e.trace.sentence_start,
                e.trace.p_fr,
                e.trace.protect,
                e.trace.tau,
                e.trace.verdict,
                cands.join(" ")
            );
        }
    }
}

#[derive(Default)]
struct SuggestStats {
    queries: usize,
    offered: usize,
    top1: usize,
    top3: usize,
    chars_total: usize,
    chars_saved: usize,
    us: Vec<f32>,
}

impl SuggestStats {
    fn record(&mut self, got: &[engine::predict::Suggestion], target: &str, pre_len: usize, dt_us: f32) {
        self.queries += 1;
        self.us.push(dt_us);
        let word_len = target.chars().count();
        self.chars_total += word_len + 1;
        if got.is_empty() {
            return;
        }
        self.offered += 1;
        let hit = |s: &engine::predict::Suggestion| s.word.eq_ignore_ascii_case(target) || s.word.to_lowercase() == target.to_lowercase();
        if hit(&got[0]) {
            self.top1 += 1;
            self.chars_saved += word_len.saturating_sub(pre_len);
        }
        if got.iter().any(hit) {
            self.top3 += 1;
        }
    }

    fn pct(a: usize, b: usize) -> f32 {
        if b == 0 { 0.0 } else { 100.0 * a as f32 / b as f32 }
    }

    fn pct_us(&mut self, q: f32) -> f32 {
        if self.us.is_empty() {
            return 0.0;
        }
        self.us.sort_by(|a, b| a.total_cmp(b));
        let idx = ((self.us.len() - 1) as f32 * q).round() as usize;
        self.us[idx.min(self.us.len() - 1)]
    }

    fn merge(&mut self, other: &SuggestStats) {
        self.queries += other.queries;
        self.offered += other.offered;
        self.top1 += other.top1;
        self.top3 += other.top3;
        self.chars_total += other.chars_total;
        self.chars_saved += other.chars_saved;
        self.us.extend_from_slice(&other.us);
    }
}

fn run_suggest_bench(data: DataSet, params: Params, dirs: &[PathBuf], load_ms: f64) {
    let mut eng = Engine::new(data, params);
    eng.on_session_start();
    let files = ["clean_en.txt", "clean_fr.txt", "clean_mixed.txt"];
    let mut tot_p2 = SuggestStats::default();
    let mut tot_p3 = SuggestStats::default();
    let mut tot_nx = SuggestStats::default();
    let t_all = Instant::now();
    println!("eval --suggest: data loaded in {load_ms:.1} ms");
    println!("{:<22} {:>7} | {:>19} | {:>23} | {:>19}", "file", "words", "prefix-2 (off/t1/t3)", "prefix-3 (off/t1/t3/ksr)", "next (off/t1/t3)");
    for name in files {
        let Some(path) = dirs.iter().map(|d| d.join(name)).find(|p| p.is_file()) else { continue };
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let prior = match name {
            "clean_en.txt" => Some(0.05),
            "clean_fr.txt" => Some(0.95),
            _ => Some(0.5),
        };
        let mut p2 = SuggestStats::default();
        let mut p3 = SuggestStats::default();
        let mut nx = SuggestStats::default();
        let mut words_seen = 0usize;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut before = String::new();
            for raw in line.split_whitespace() {
                let core = raw.trim_matches(|c: char| !c.is_alphanumeric());
                if !core.is_empty() && core.chars().all(|c| c.is_alphabetic()) {
                    words_seen += 1;
                    let n_ch = core.chars().count();
                    if !before.is_empty() {
                        let t0 = Instant::now();
                        let got = eng.suggest(&before, "", None, prior, engine::Layout::UsIntl, 3);
                        nx.record(&got, core, 0, t0.elapsed().as_secs_f32() * 1e6);
                    }
                    if n_ch >= 5 && core.chars().all(|c| c.is_lowercase()) {
                        let pre2: String = core.chars().take(2).collect();
                        let t0 = Instant::now();
                        let g2 = eng.suggest(&before, &pre2, None, prior, engine::Layout::UsIntl, 3);
                        p2.record(&g2, core, 2, t0.elapsed().as_secs_f32() * 1e6);

                        let pre3: String = core.chars().take(3).collect();
                        let t1 = Instant::now();
                        let g3 = eng.suggest(&before, &pre3, None, prior, engine::Layout::UsIntl, 3);
                        p3.record(&g3, core, 3, t1.elapsed().as_secs_f32() * 1e6);
                    }
                }
                before.push_str(raw);
                before.push(' ');
            }
            eng.learn_phrases(line, true, None);
        }
        println!(
            "{:<22} {:>7} | {:>4.1}/{:>4.1}/{:>4.1}% ({:>4.1}µs) | {:>4.1}/{:>4.1}/{:>4.1}/{:>4.1}% ({:>4.1}µs) | {:>4.1}/{:>4.1}/{:>4.1}% ({:>4.1}µs)",
            name,
            words_seen,
            SuggestStats::pct(p2.offered, p2.queries),
            SuggestStats::pct(p2.top1, p2.offered),
            SuggestStats::pct(p2.top3, p2.offered),
            p2.pct_us(0.5),
            SuggestStats::pct(p3.offered, p3.queries),
            SuggestStats::pct(p3.top1, p3.offered),
            SuggestStats::pct(p3.top3, p3.offered),
            SuggestStats::pct(p3.chars_saved, p3.chars_total),
            p3.pct_us(0.5),
            SuggestStats::pct(nx.offered, nx.queries),
            SuggestStats::pct(nx.top1, nx.offered),
            SuggestStats::pct(nx.top3, nx.offered),
            nx.pct_us(0.5),
        );
        tot_p2.merge(&p2);
        tot_p3.merge(&p3);
        tot_nx.merge(&nx);
    }
    let (p2_50, p2_99) = (tot_p2.pct_us(0.5), tot_p2.pct_us(0.99));
    let (p3_50, p3_99) = (tot_p3.pct_us(0.5), tot_p3.pct_us(0.99));
    let (nx_50, nx_99) = (tot_nx.pct_us(0.5), tot_nx.pct_us(0.99));
    println!(
        "{:<22} {:>7} | {:>4.1}/{:>4.1}/{:>4.1}% (p50 {:>4.1} / p99 {:>5.1}µs) | {:>4.1}/{:>4.1}/{:>4.1}/{:>4.1}% (p50 {:>4.1} / p99 {:>5.1}µs) | {:>4.1}/{:>4.1}/{:>4.1}% (p50 {:>4.1} / p99 {:>5.1}µs)",
        "OVERALL",
        tot_nx.queries,
        SuggestStats::pct(tot_p2.offered, tot_p2.queries),
        SuggestStats::pct(tot_p2.top1, tot_p2.offered),
        SuggestStats::pct(tot_p2.top3, tot_p2.offered),
        p2_50,
        p2_99,
        SuggestStats::pct(tot_p3.offered, tot_p3.queries),
        SuggestStats::pct(tot_p3.top1, tot_p3.offered),
        SuggestStats::pct(tot_p3.top3, tot_p3.offered),
        SuggestStats::pct(tot_p3.chars_saved, tot_p3.chars_total),
        p3_50,
        p3_99,
        SuggestStats::pct(tot_nx.offered, tot_nx.queries),
        SuggestStats::pct(tot_nx.top1, tot_nx.offered),
        SuggestStats::pct(tot_nx.top3, tot_nx.offered),
        nx_50,
        nx_99,
    );
    println!("done in {:.2} s", t_all.elapsed().as_secs_f64());
}
