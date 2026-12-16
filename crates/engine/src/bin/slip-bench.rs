//! Measures the two-word decisions (`pair.rs`) on plain sentences, one per line:
//!
//!   slip-bench clean <file> [lines]   every pair as written: each change is listed (all false,
//!                                     but for the typos of the corpus itself)
//!   slip-bench slip  <file> [lines]   one pair in four typed with its space a letter off
//!   slip-bench typo  <file> [lines]   one word in four with an ordinary slip (swap, missing,
//!                                     doubled, extra or neighbouring letter): none may be
//!                                     taken for a moved space
//!   slip-bench grave <file> [lines]   every a / à typed as the other one
//!
//! The engine data is data/build/bin. Nothing is learned between lines.
use engine::{Context, DataSet, Decision, Engine, Params, Strength};
use std::path::PathBuf;

#[derive(Default)]
struct Out {
    tried: usize,
    right: usize,
    wrong: usize,
    list: String,
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (Some(mode), Some(file)) = (a.first(), a.get(1)) else {
        eprintln!("slip-bench clean|slip|typo|grave <file> [lines] [param=value ...]");
        std::process::exit(2);
    };
    let n = a.get(2).and_then(|x| x.parse().ok()).unwrap_or(usize::MAX);
    let data = DataSet::load(&PathBuf::from("data/build/bin")).expect("data/build/bin");
    let mut params = Params::default().with_strength(Strength::Balanced);
    // (tuning: name=value after the line count)
    for kv in a.iter().skip(3) {
        let (k, v) = kv.split_once('=').expect("name=value");
        let v: f32 = v.parse().expect("a number");
        match k {
            "respell" => params.ps_respell = v,
            "both" => params.ps_respell_both = v,
            "lost" => params.ps_lost = v,
            "lost_unseen" => params.ps_lost_unseen = v,
            "fixable" => params.ps_fixable = v,
            "fixable_unseen" => params.ps_fixable_unseen = v,
            _ => panic!("{k}?"),
        }
    }
    let mut e = Engine::new(data, params);
    e.on_session_start();
    let e = &e;
    let text = std::fs::read_to_string(file).expect("the sentences");
    let lines: Vec<&str> = text.lines().take(n).collect();
    let outs: Vec<Out> = std::thread::scope(|s| {
        let hs: Vec<_> = lines.chunks(lines.len().div_ceil(4).max(1)).map(|ch| s.spawn(move || run(e, mode, ch))).collect();
        hs.into_iter().map(|h| h.join().expect("a worker")).collect()
    });
    for o in &outs {
        print!("{}", o.list);
    }
    let sum = |f: fn(&Out) -> usize| outs.iter().map(f).sum::<usize>();
    let (t, r, w) = (sum(|o| o.tried), sum(|o| o.right), sum(|o| o.wrong));
    println!("{mode}: {t} pairs, right {r} ({:.2}%), wrong {w} ({:.4}%)", 100.0 * r as f64 / t.max(1) as f64, 100.0 * w as f64 / t.max(1) as f64);
}

fn run(e: &Engine, mode: &str, lines: &[&str]) -> Out {
    let mut o = Out::default();
    let mut rng = 12345u64;
    let word = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_alphabetic() || c == '\'');
    for l in lines {
        let mut at = 0;
        let w: Vec<(usize, &str)> = l
            .split(' ')
            .map(|w| {
                let s = at;
                at += w.len() + 1;
                (s, w)
            })
            .collect();
        for k in 0..w.len().saturating_sub(1) {
            let (x, y) = (w[k].1, w[k + 1].1.trim_end_matches(['.', ',', '!', '?', ';', ':']));
            if !word(x) || !word(y) {
                continue;
            }
            let before = &l[..w[k].0];
            let (tx, ty): (String, String) = match mode {
                "clean" => (x.into(), y.into()),
                "grave" => match x {
                    "a" => ("à".into(), y.into()),
                    "à" => ("a".into(), y.into()),
                    _ => continue,
                },
                "typo" => {
                    let mut next = || {
                        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        (rng >> 33) as usize
                    };
                    if !next().is_multiple_of(4) {
                        continue;
                    }
                    let second = next().is_multiple_of(2);
                    let mut c: Vec<char> = if second { y } else { x }.chars().collect();
                    if c.len() < 2 {
                        continue;
                    }
                    let i = next() % c.len();
                    match next() % 5 {
                        0 if i + 1 < c.len() => c.swap(i, i + 1),
                        1 => drop(c.remove(i)),
                        2 => c.insert(i, c[i]),
                        3 => c.insert(i, (b'a' + (next() % 26) as u8) as char),
                        _ => {
                            const ROWS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
                            let low = c[i].to_ascii_lowercase();
                            let Some((row, at)) = ROWS.iter().find_map(|r| r.find(low).map(|at| (r, at))) else { continue };
                            let to = if at + 1 < row.len() && next().is_multiple_of(2) { at + 1 } else { at.saturating_sub(1) };
                            c[i] = row.as_bytes()[to] as char;
                        }
                    }
                    let t: String = c.into_iter().collect();
                    if second { (x.into(), t) } else { (t, y.into()) }
                }
                _ => {
                    rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    if !(rng >> 33).is_multiple_of(4) {
                        continue;
                    }
                    let (xc, yc): (Vec<char>, Vec<char>) = (x.chars().collect(), y.chars().collect());
                    if (rng >> 40).is_multiple_of(2) {
                        if xc.len() < 2 {
                            continue;
                        }
                        (xc[..xc.len() - 1].iter().collect(), xc[xc.len() - 1..].iter().chain(&yc).collect())
                    } else {
                        if yc.len() < 2 {
                            continue;
                        }
                        (xc.iter().chain(&yc[..1]).collect(), yc[1..].iter().collect())
                    }
                }
            };
            o.tried += 1;
            let mut ctx = Context::new(before, &ty);
            ctx.stats = None;
            if let Decision::Replace { text, reason, .. } = e.decide_pair(&ctx, &tx) {
                let gold = format!("{x} {y}");
                if mode != "clean" && text.to_lowercase() == gold.to_lowercase() {
                    o.right += 1;
                } else {
                    o.wrong += 1;
                    o.list.push_str(&format!("{reason:?}\t{before}|{tx} {ty}|{text}\n"));
                }
            }
        }
    }
    o
}
