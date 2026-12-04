# engine

WinAutocorrect's correction engine: a pure Rust library (no Windows dependency) that decides, at
each word boundary, whether the word just typed should change. English and French in the same
sentence, typos, missing accents and capitals; never a known word's letters, never a name.
How it works: [docs/ENGINE.md](../../docs/ENGINE.md). Results: [docs/research/M1-engine.md](../../docs/research/M1-engine.md).

## Use

```rust
let data = engine::DataSet::load(Path::new("data/build/bin"))?;
let mut engine = engine::Engine::new(data, engine::Params::default());
engine.on_session_start();
match engine.decide(&engine::Context::new("I went to ", "teh")) {
    engine::Decision::Replace { text, kind, confidence, reason } => { /* inject */ }
    engine::Decision::Leave => {}
}
```

`Context` also takes the boundary key, the layout (`Layout::UsIntl` / `Azerty`), the field kind,
Caps Lock, the typing stats, the window's word hashes (`engine::token_hash`) and the app key.
Learning: `on_correction`, `on_revert`, `on_word_typed`, `on_session_start`; the user's lists through
`engine.personal_mut()` (`load_user_list`, `learned_text`, `load_learned`).

## Data

`build-data` turns the pipeline's TSVs into memory-mapped artifacts (92 MB, 2 s, loads in < 1 ms):

```
cargo run --profile iter --bin build-data -- data/build data/build/bin
```

## Check

```
cargo test --offline                       # 84 unit and end-to-end tests on tests/fixtures
cargo clippy --offline --all-targets       # zero warnings
cargo run --profile iter --bin eval -- --dump-errors 20 --dump-misses 20
cargo run --profile iter --bin eval -- --json > eval.json
cargo run --profile iter --bin eval -- --tune 3 --random 400 --write-params tuned.json
```

`eval` runs every `data/eval*/*.tsv` and `clean_*.txt` and prints false corrections per 1,000
clean words, name mangling (first sighting / seen before), precision and recall (all, and
distance-1 words of 4+ letters), accent precision and recall, and latency p50 / p99 / max.

## Build

Edition 2024, rustc 1.99. Crates: `fst`, `memmap2`, `smallvec`, `serde`, `serde_json`. Build with
`cargo build -j 4` (the workspace caps jobs so a game keeps the other cores). Profiles: `release`
(fat LTO), `iter` (near-release speed, incremental).
