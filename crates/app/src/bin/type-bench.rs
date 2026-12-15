//! The typing bench and its correctness gate (docs/research/speed-plan.md, step 0).
//!
//! Types eval text key by key through the whole keystroke path (`winautocorrect::sim`: the
//! hook model, the composer, `typing::Machine`, the real engine), one line per session, and
//! records what the user would end up with: the final text of each line and every correction.
//! With `--suggest`, the suggestions after every key too (as the app asks for them).
//!
//! It prints timings (median, p90, p99 per key) and one SHA-256 over everything recorded:
//! an optimisation must leave that hash unchanged unless it means to change the output.
//! `--out FILE` writes the transcript (public text only: never for `--private`), `--check
//! FILE` compares with a transcript written before and lists the lines that differ.
//!
//! Usage: type-bench [--bin DIR] [--root DIR] [--private] [--suggest] [--out FILE] [--check FILE]

use std::path::{Path, PathBuf};
use std::time::Instant;

use engine::{DataSet, Engine, FieldKind, Params};
use winautocorrect::data::{Sha256, hex};
use winautocorrect::sim::Sim;

struct Args {
    root: PathBuf,
    bin: Option<PathBuf>,
    private: bool,
    suggest: bool,
    out: Option<PathBuf>,
    check: Option<PathBuf>,
    line: Option<String>,
}

fn args() -> Args {
    let mut a = Args { root: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(".."), bin: None, private: false, suggest: false, out: None, check: None, line: None };
    let mut it = std::env::args().skip(1);
    while let Some(f) = it.next() {
        match f.as_str() {
            "--root" => a.root = PathBuf::from(it.next().expect("--root DIR")),
            "--bin" => a.bin = Some(PathBuf::from(it.next().expect("--bin DIR"))),
            "--private" => a.private = true,
            "--suggest" => a.suggest = true,
            "--out" => a.out = Some(PathBuf::from(it.next().expect("--out FILE"))),
            "--line" => a.line = Some(it.next().expect("--line TEXT")),
            "--check" => a.check = Some(PathBuf::from(it.next().expect("--check FILE"))),
            _ => {
                eprintln!("type-bench [--bin DIR] [--root DIR] [--private] [--suggest] [--out FILE] [--check FILE]");
                std::process::exit(2);
            }
        }
    }
    a
}

/// The typed text of an eval file: column 2 of a .tsv (rows not starting with '#'), or each
/// line of a .txt.
fn lines_of(path: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        eprintln!("(missing: {})", path.display());
        return vec![];
    };
    let tsv = path.extension().is_some_and(|e| e == "tsv");
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| if tsv { l.split('\t').nth(1).map(str::to_string) } else { Some(l.to_string()) })
        .filter(|l| !l.trim().is_empty())
        .collect()
}

fn pct(v: &mut [u64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable();
    v[((v.len() - 1) as f64 * p).round() as usize] as f64 / 1000.0
}

fn main() {
    let a = args();
    let bin = a.bin.clone().unwrap_or_else(|| a.root.join("data").join("build").join("bin"));
    let mut sets: Vec<(&str, Vec<String>)> = vec![];
    let ev = a.root.join("data").join("eval");
    for f in ["web_en.tsv", "sentence_en.tsv", "sentence_fr.tsv", "grammar_en.tsv", "grammar_fr.tsv", "clean_en.txt", "clean_fr.txt", "clean_mixed.txt"] {
        sets.push((f, lines_of(&ev.join(f))));
    }
    if a.private {
        let pv = a.root.join("data").join("eval-private");
        for f in ["web_en.tsv", "held_en.tsv", "clean_user.txt"] {
            sets.push((f, lines_of(&pv.join(f))));
        }
    }

    let t_load = Instant::now();
    let data = DataSet::load(&bin).expect("engine data");
    let mut e = Engine::new(data, Params::default());
    e.on_session_start();
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    let mut sim = Sim::new(e, FieldKind::Text);
    if let Some(line) = &a.line {
        sim.trace = true;
        for c in format!("{line} ").chars() {
            eprintln!("key {c:?}");
            sim.type_str(&c.to_string());
        }
        println!("{:?}\n{:?}", sim.text(), sim.corrections);
        return;
    }

    let mut hash = Sha256::new();
    let mut transcript = String::new();
    let mut sug_ns: Vec<u64> = vec![];
    let (mut n_lines, mut n_keys, mut n_corr, mut n_sug) = (0usize, 0usize, 0usize, 0usize);
    let t0 = Instant::now();
    for (name, lines) in &sets {
        for line in lines {
            sim.new_session();
            sim.corrections.clear();
            let mut sug_line = Sha256::new();
            let text = format!("{line} ");
            if a.suggest {
                for c in text.chars() {
                    sim.type_str(&c.to_string());
                    let (before, prefix) = sim.machine.suggest_context();
                    if prefix.is_empty() && !before.ends_with(' ') {
                        continue;
                    }
                    let f = sim.machine.field();
                    let t = Instant::now();
                    let s = sim.engine.suggest(&before, &prefix, f.app.as_deref(), f.p_fr_prior, f.layout, 3);
                    sug_ns.push(t.elapsed().as_nanos() as u64);
                    n_sug += 1;
                    for x in &s {
                        sug_line.update(x.word.as_bytes());
                        sug_line.update(b"|");
                    }
                    sug_line.update(b"\n");
                }
            } else {
                sim.type_str(&text);
            }
            n_lines += 1;
            n_keys += text.chars().count();
            n_corr += sim.corrections.len();
            let corr: Vec<String> = sim.corrections.iter().map(|(t, c)| format!("{t}>{c}")).collect();
            let mut row = format!("{name}\t{}\t{}", sim.text(), corr.join(";"));
            if a.suggest {
                row.push('\t');
                row.push_str(&hex(&sug_line.finish())[..16]);
            }
            row.push('\n');
            hash.update(row.as_bytes());
            if !a.private {
                transcript.push_str(&row);
            }
        }
    }
    let wall = t0.elapsed().as_secs_f64();
    let mut key_ns = std::mem::take(&mut sim.key_ns);
    let sum_key: u64 = key_ns.iter().sum();
    println!("data {}: loaded in {load_ms:.2} ms", bin.display());
    println!("{n_lines} lines, {n_keys} keys, {n_corr} corrections; wall {wall:.2} s");
    println!(
        "Machine::key per key (µs): mean {:.2} p50 {:.2} p90 {:.2} p99 {:.2} max {:.1}; total {:.0} ms",
        sum_key as f64 / key_ns.len().max(1) as f64 / 1000.0,
        pct(&mut key_ns, 0.5),
        pct(&mut key_ns, 0.9),
        pct(&mut key_ns, 0.99),
        pct(&mut key_ns, 1.0),
        sum_key as f64 / 1e6
    );
    println!("arms {}, boundaries swallowed {}, swallowed and passed on unchanged {}", sim.arms, sim.swallowed, sim.passed);
    if a.suggest {
        let s: u64 = sug_ns.iter().sum();
        println!(
            "suggest per call (µs): {n_sug} calls, mean {:.2} p50 {:.2} p90 {:.2} p99 {:.2} max {:.1}; total {:.0} ms",
            s as f64 / sug_ns.len().max(1) as f64 / 1000.0,
            pct(&mut sug_ns, 0.5),
            pct(&mut sug_ns, 0.9),
            pct(&mut sug_ns, 0.99),
            pct(&mut sug_ns, 1.0),
            s as f64 / 1e6
        );
    }
    println!("gate sha256 {}{}", hex(&hash.finish()), if a.suggest { " (with suggestions)" } else { "" });
    if let Some(p) = &a.out {
        if a.private {
            eprintln!("--out is refused with --private (private text never leaves the hash)");
        } else {
            std::fs::write(p, &transcript).expect("write --out");
        }
    }
    if let Some(p) = &a.check {
        let old = std::fs::read_to_string(p).expect("read --check");
        let (mut same, mut diff) = (0, 0);
        for (o, n) in old.lines().zip(transcript.lines()) {
            if o == n {
                same += 1;
            } else {
                diff += 1;
                if diff <= 20 {
                    println!("- {o}\n+ {n}");
                }
            }
        }
        println!("check: {same} lines same, {diff} differ{}", if old.lines().count() != transcript.lines().count() { " (line counts differ)" } else { "" });
    }
}
