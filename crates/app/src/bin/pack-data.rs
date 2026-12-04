//! pack-data: writes the data package for a release: `data-manifest.json` plus one asset per
//! file (zstd-compressed by default) for the 8 engine files of `data/build/bin` and the
//! texts of `data/licenses`. Attach every file of the output folder to a GitHub release and
//! point the app's `data_url` setting at the release's download folder.
//!
//!   pack-data [--bin DIR] [--licenses DIR] [--out DIR] [--version V] [--no-zst]
//!   defaults: data/build/bin, data/licenses, target/data-package, today's date (UTC)
//! Doc: docs/APP.md "Engine data".

use std::path::PathBuf;

use winautocorrect::data;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut bin = PathBuf::from("data/build/bin");
    let mut licenses = PathBuf::from("data/licenses");
    let mut out = PathBuf::from("target/data-package");
    let mut version: Option<String> = None;
    let mut compress = true;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--bin" => bin = PathBuf::from(args.next().unwrap_or_default()),
            "--licenses" => licenses = PathBuf::from(args.next().unwrap_or_default()),
            "--out" => out = PathBuf::from(args.next().unwrap_or_default()),
            "--version" => version = args.next(),
            "--no-zst" => compress = false,
            "-h" | "--help" => {
                println!("pack-data [--bin DIR] [--licenses DIR] [--out DIR] [--version V] [--no-zst]");
                return;
            }
            _ => {
                eprintln!("pack-data: unknown argument {a}");
                std::process::exit(2);
            }
        }
    }
    let version = version.unwrap_or_else(|| {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let (y, m, d) = winautocorrect::log::utc_civil(secs as i64);
        format!("{y:04}-{m:02}-{d:02}")
    });
    let files = match data::package(&bin, &licenses) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("pack-data: {e}");
            std::process::exit(1);
        }
    };
    let t0 = std::time::Instant::now();
    match data::pack(&files, &version, compress, &out) {
        Ok(m) => {
            let mut plain = 0u64;
            let mut packed = 0u64;
            println!("{:<34} {:>12} {:>12}  sha256", "file", "bytes", "asset");
            for f in &m.files {
                plain += f.bytes;
                packed += f.transfer_bytes();
                println!("{:<34} {:>12} {:>12}  {}", f.name, f.bytes, f.transfer_bytes(), &f.sha256[..16]);
            }
            println!("{} files, {:.1} MB plain, {:.1} MB to download, version {}, in {:.1} s -> {}", m.files.len(), plain as f64 / 1_048_576.0, packed as f64 / 1_048_576.0, m.version, t0.elapsed().as_secs_f64(), out.display());
        }
        Err(e) => {
            eprintln!("pack-data: {e}");
            std::process::exit(1);
        }
    }
}
