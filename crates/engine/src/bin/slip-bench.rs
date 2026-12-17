//! Measures the two-word decisions (`pair.rs`) on plain sentences, one per line:
//!
//!   slip-bench clean <file> [lines]   every pair as written: each change is listed (all false,
//!                                     but for the typos of the corpus itself)
//!   slip-bench slip  <file> [lines]   one pair in four typed with its space a letter off
//!   slip-bench typo  <file> [lines]   one word in four with an ordinary slip (swap, missing,
//!                                     doubled, extra or neighbouring letter): none may be
//!                                     taken for a moved space
//!   slip-bench grave <file> [lines]   every a / à typed as the other one
//!   slip-bench accent <file> [lines]  every word typed without its accents, when that is a word
//!                                     the dictionary knows (ca, tres, meme): put back at once or
//!                                     when the next word ends; a word that has none must stay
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
        eprintln!("slip-bench clean|slip|typo|grave|accent <file> [lines] [param=value ...]");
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
            "min0" => params.ps_min[0] = v,
            "min1" => params.ps_min[1] = v,
            "min2" => params.ps_min[2] = v,
            "right" => params.ag_right = v,
            "left" => params.ag_left = v,
            "to_grave" => params.ag_to_grave = v,
            "shared" => params.ps_shared = v,
            "rival" => params.ag_rival = v,
            "to_verb" => params.ag_to_verb = v,
            "cross" => params.accent_cross_min_odds = v,
            "reading" => params.accent_cross_reading = v,
            _ => panic!("{k}?"),
        }
    }
    let mut e = Engine::new(data, params);
    e.on_session_start();
    let e = &e;
    let text = std::fs::read_to_string(file).expect("the sentences");
    let lines: Vec<&str> = text.lines().take(n).collect();
    let outs: Vec<Out> = std::thread::scope(|s| {
        let hs: Vec<_> = lines.chunks(lines.len().div_ceil(4).max(1)).map(|ch| s.spawn(move || if mode == "accent" { accents(e, ch) } else { run(e, mode, ch) })).collect();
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
            if mode == "grave" && std::env::var_os("SLIP_DUMP").is_some() {
                let d = e.decide_pair(&ctx, &tx);
                let did = match &d {
                    Decision::Replace { text, .. } if text.to_lowercase() == format!("{x} {y}").to_lowercase() => "right",
                    Decision::Replace { .. } => "wrong",
                    _ => "leave",
                };
                let f = e.grave_features(before, &ty).map(|v| format!("{v:.3}")).join(",");
                let fr = e.a_grave(&ctx).map_or(-1.0, |g| g.2);
                o.list.push_str(&format!("G\t{}\t{did}\t{fr:.2}\t{f}\t{before}\t{x} {y}\n", (x == "à") as u8));
            } else if std::env::var_os("SLIP_DUMP").is_some() {
                // every reading and what speaks for it, for tuning: tab-separated
                let gold = format!("{x} {y}").to_lowercase();
                let d = e.decide_pair(&ctx, &tx);
                let got = if let Decision::Replace { text, .. } = &d { text.to_lowercase() } else { String::new() };
                let did = if got.is_empty() { "leave" } else if got == gold { "right" } else { "wrong" };
                let rs = e.shift_readings(&ctx, &tx, true);
                for r in &rs {
                    let t = format!("{} {}", r.first, r.second).to_lowercase();
                    let x = engine::pair::features(r, &tx, &ty).map(|v| format!("{v}")).join(",");
                    o.list.push_str(&format!("R\t{}\t{did}\t{}\t{}\t{x}\t{:.2}\t{before}\t{tx} {ty}\t{t}\n", (t == gold) as u8, r.unknown, r.accents as u8, e.shift_odds(r, &tx, &ty)));
                }
                if !rs.iter().any(|r| format!("{} {}", r.first, r.second).to_lowercase() == gold) {
                    o.list.push_str(&format!("N\t0\t{did}\t\t\t\t\t{before}\t{tx} {ty}\t{gold}\n"));
                }
            }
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

/// One word at a time: `ca` for `ça`, asked at its own space and again once the next word is there.
fn accents(e: &Engine, lines: &[&str]) -> Out {
    let mut o = Out::default();
    for l in lines {
        let mut at = 0;
        for tok in l.split(' ') {
            let start = at;
            at += tok.len() + 1;
            let w = tok.trim_end_matches(['.', ',', '!', '?', ';', ':']);
            if w.is_empty() || !w.chars().all(char::is_alphabetic) {
                continue;
            }
            let chars: Vec<char> = w.chars().collect();
            let bare = engine::token::Chars::from_slice(&chars).skeleton().to_string_alloc();
            let lower = w.to_lowercase();
            let typed = if bare == lower { w.to_string() } else { bare };
            let accented = typed != w;
            if accented && e.data().lexicon.lookup_str(&typed).is_none() {
                continue;
            }
            o.tried += accented as usize;
            let mut ctx = Context::new(&l[..start], &typed);
            ctx.boundary = tok[w.len()..].chars().next().unwrap_or(if at > l.len() { '\n' } else { ' ' });
            let mut d = e.decide(&ctx);
            let next = l.get(at..).and_then(|r| r.split(' ').next()).unwrap_or("");
            let after = format!("{next} ");
            let mut when = "space";
            // (`ca` is asked again either way: what follows can put it back)
            if w == tok && !next.is_empty() && (typed.eq_ignore_ascii_case("ca") || !matches!(&d, Decision::Replace { text, .. } if text.to_lowercase() != typed)) {
                ctx.after = &after;
                d = e.decide(&ctx);
                when = "next";
            }
            let (got, cross) = match &d {
                Decision::Replace { text, reason, .. } => (text.to_lowercase(), matches!(reason, engine::Reason::AccentCross)),
                _ => (typed.to_lowercase(), false),
            };
            let what = if accented && got == lower {
                o.right += 1;
                "fixed"
            } else if cross {
                o.wrong += 1;
                "WRONG"
            } else if accented {
                "missed"
            } else {
                continue;
            };
            o.list.push_str(&format!("{what}\t{when}\t{typed}\t{got}\t{}|{after}\n", &l[..start]));
        }
    }
    o
}
