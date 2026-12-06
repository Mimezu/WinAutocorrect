//! The real model: the batched pass (prefix and its last token decoded once, the variants on
//! their own sequences) gives the same log-probabilities as the slow reference (one pass per
//! variant), for one-token and longer variants, with a cold and a warm cache. Skipped when the
//! M0 bench download (spikes/bench/dl) is absent.

use std::path::PathBuf;

use sentence::{Llama, LlamaConfig, Lm};

fn load(batched: bool) -> Option<Llama> {
    let dl = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("spikes").join("bench").join("dl");
    let mut c = LlamaConfig::new(dl.join("llama-cpu").join("bin"), dl.join("model").join("Qwen3-0.6B-Q8_0.gguf"));
    c.batched = batched;
    c.threads = 4;
    if !c.model.exists() || !c.dll_dir.exists() {
        eprintln!("skipped: no model in {}", dl.display());
        return None;
    }
    Some(Llama::load(&c).expect("model loads"))
}

#[test]
fn the_shared_pass_scores_like_the_reference() {
    let (Some(mut fast), Some(mut slow)) = (load(true), load(false)) else { return };
    let mut prefix = vec![fast.start_token()];
    prefix.extend(fast.tokenize("Here is a text written in correct English. Yesterday we went to the"));
    let variants: Vec<Vec<_>> = ["beach with our friends", "beech", " store and bought bread", "market"].iter().map(|v| fast.tokenize(v)).collect();
    assert!(variants.iter().any(|v| v.len() >= 3), "some variants span several tokens");
    let want = slow.score(&prefix, &variants).expect("reference");
    for round in 0..2 {
        // (round 1: the prefix is cached from round 0)
        let got = fast.score(&prefix, &variants).expect("batched");
        assert!(fast.shares_prefix(), "round {round}: the shared pass failed and fell back");
        for (g, w) in got.iter().zip(&want) {
            assert_eq!(g.len(), w.len());
            for (a, b) in g.iter().zip(w) {
                assert!((a - b).abs() < 0.05, "round {round}: {a} vs {b}");
            }
        }
    }
    // a longer prefix that shares the start
    let mut longer = prefix.clone();
    longer.extend(fast.tokenize(" beach. Then we"));
    let v2: Vec<Vec<_>> = ["went home", "go home together"].iter().map(|v| fast.tokenize(v)).collect();
    let want = slow.score(&longer, &v2).expect("reference");
    let got = fast.score(&longer, &v2).expect("batched");
    assert!(fast.shares_prefix());
    for (g, w) in got.iter().zip(&want) {
        for (a, b) in g.iter().zip(w) {
            assert!((a - b).abs() < 0.05, "{a} vs {b}");
        }
    }
}
