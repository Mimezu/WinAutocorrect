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
                println!("eval [--bin DIR] [--eval DIR]... [--json] [--dump-errors N] [--dump-misses N] [--strength careful|balanced|bold] [--param k=v]... [--params f.json] [--only NAME] [--no-window] [--no-lang-prior] [--tune [passes]] [--write-params f.json]");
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
