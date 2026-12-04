//! build-data: data/build/*.tsv -> data/build/bin/ (fst + indexes, memory-mapped at load).
//! Usage: build-data [tsv_dir] [out_dir] [--d2-min-fpm F] [--corpus-min-fpm F] [--index-min-fpm F]
//! Prints every file's size, the build time and the load time of the result. Doc: docs/ENGINE.md §7.

use std::path::PathBuf;
use std::time::Instant;

use engine::dataset::{BuildOptions, DataSet, build};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut tsv = PathBuf::from("data/build");
    let mut out: Option<PathBuf> = None;
    let mut opts = BuildOptions::default();
    let mut positional = 0;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--d2-min-fpm" => opts.d2_min_fpm = args.next().and_then(|v| v.parse().ok()).unwrap_or(opts.d2_min_fpm),
            "--corpus-min-fpm" => opts.corpus_min_fpm = args.next().and_then(|v| v.parse().ok()).unwrap_or(opts.corpus_min_fpm),
            "--index-min-fpm" => opts.index_min_fpm = args.next().and_then(|v| v.parse().ok()).unwrap_or(opts.index_min_fpm),
            "-h" | "--help" => {
                println!("build-data [tsv_dir] [out_dir] [--d2-min-fpm F] [--corpus-min-fpm F] [--index-min-fpm F]");
                return;
            }
            _ => {
                if positional == 0 {
                    tsv = PathBuf::from(a);
                } else {
                    out = Some(PathBuf::from(a));
                }
                positional += 1;
            }
        }
    }
    let out = out.unwrap_or_else(|| tsv.join("bin"));
    println!("build-data: {} -> {}", tsv.display(), out.display());
    println!("  distance 2 indexed at fpm >= {}, corpus words protected at fpm >= {}", opts.d2_min_fpm, opts.corpus_min_fpm);
    let report = match build(&tsv, &out, &opts) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("build-data: {e}");
            std::process::exit(1);
        }
    };
    println!("  lexicon entries      {:>10}", report.lexicon_entries);
    println!("  symspell entries     {:>10}", report.symspell_entries);
    println!("  accent entries       {:>10}", report.accent_entries);
    println!("  bigrams en / fr      {:>10} / {} ({} rows skipped: words outside the lexicon)", report.bigrams_en, report.bigrams_fr, report.skipped_bigram_rows);
    println!("  corpus-only words    {:>10}", report.corpus_words);
    let mut total = 0u64;
    for (name, size) in &report.files {
        println!("  {name:<16} {:>10.2} MB", *size as f64 / 1e6);
        total += size;
    }
    println!("  total                {:>10.2} MB, built in {:.1} s", total as f64 / 1e6, report.seconds);
    let t0 = Instant::now();
    match DataSet::load(&out) {
        Ok(ds) => {
            let load = t0.elapsed();
            // touch one lookup so the first page faults are counted too
            let t1 = Instant::now();
            let _ = ds.lexicon.lookup_str("the");
            println!("  load (mmap + headers) {:.2} ms, first lookup {:.1} µs, mapped {:.2} MB", load.as_secs_f64() * 1e3, t1.elapsed().as_secs_f64() * 1e6, ds.size_bytes() as f64 / 1e6);
        }
        Err(e) => {
            eprintln!("build-data: the result does not load: {e}");
            std::process::exit(1);
        }
    }
}
