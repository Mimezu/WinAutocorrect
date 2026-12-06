//! Suggestions end to end on the fixtures (predict.rs, phrases.rs): completions, the next
//! word from the bigram model, the user's phrases globally and per app, casing, and what is
//! never learned.

use std::path::PathBuf;
use std::sync::OnceLock;

use engine::dataset::{BuildOptions, DataSet, build};
use engine::{Engine, Layout, Params};

static BIN: OnceLock<PathBuf> = OnceLock::new();

fn engine() -> Engine {
    let dir = BIN.get_or_init(|| {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures");
        let out = std::env::temp_dir().join(format!("winautocorrect-suggest-fixtures-{}", std::process::id()));
        build(&fixtures, &out, &BuildOptions::default()).expect("fixtures build");
        out
    });
    let mut e = Engine::new(DataSet::load(dir).expect("fixtures load"), Params::default());
    e.on_session_start();
    e
}

fn words(e: &Engine, before: &str, prefix: &str, app: Option<&str>) -> Vec<String> {
    e.suggest(before, prefix, app, None, Layout::UsIntl, 3).into_iter().map(|s| s.word).collect()
}

#[test]
fn a_prefix_completes_to_the_likely_word_in_the_typed_casing() {
    let e = engine();
    assert_eq!(words(&e, "we went to ", "sc", None).first().map(String::as_str), Some("school"));
    assert_eq!(words(&e, "we went to ", "Sc", None).first().map(String::as_str), Some("School"));
    assert_eq!(words(&e, "we went to ", "SC", None).first().map(String::as_str), Some("SCHOOL"));
    // one letter is not enough, and a completion adds at least two
    assert!(words(&e, "we went to ", "s", None).is_empty());
    assert!(!words(&e, "", "th", None).contains(&"the".to_string()));
    // the dictionary casing
    assert!(words(&e, "we met in ", "Pa", None).contains(&"Paris".to_string()));
}

#[test]
fn the_next_word_comes_from_the_bigrams_when_it_is_likely() {
    let e = engine();
    assert_eq!(words(&e, "we went ", "", None).first().map(String::as_str), Some("to"));
    // nothing likely enough after an unknown word
    assert!(words(&e, "zzqx ", "", None).is_empty());
    // never inside code
    assert!(words(&e, "`we went ", "", None).is_empty());
}

#[test]
fn phrases_are_learned_globally_and_per_app() {
    let mut e = engine();
    for _ in 0..3 {
        e.learn_phrases("we went to school", true, Some("slack"));
        e.learn_phrases("we went to London", true, Some("word"));
    }
    assert_eq!(words(&e, "we went to ", "", Some("slack")).first().map(String::as_str), Some("school"));
    assert_eq!(words(&e, "we went to ", "", Some("word")).first().map(String::as_str), Some("London"));
    // the global table holds both (and, split evenly, neither is sure enough to show)
    assert_eq!(e.phrases().followers("", "went to").len(), 2);
    assert!(words(&e, "we went to ", "", None).is_empty());
    // the app's table outweighs the global one
    e.learn_phrases("we went to London", true, Some("slack"));
    assert_eq!(words(&e, "we went to ", "", Some("slack")).first().map(String::as_str), Some("school"));
    // a sentence start learned: "We" at the start of a field
    assert_eq!(words(&e, "", "", Some("slack")).first().map(String::as_str), Some("We"));
}

#[test]
fn unknown_words_and_punctuation_break_the_runs() {
    let mut e = engine();
    e.learn_phrases("we zzqx school. went to", false, None);
    assert!(e.phrases().followers("", "we").is_empty(), "an unknown word is never learned or bridged");
    assert!(e.phrases().followers("", "zzqx").is_empty());
    assert_eq!(e.phrases().followers("", "^"), &[("went".to_string(), 1.0)]);
    assert_eq!(e.phrases().followers("", "went"), &[("to".to_string(), 1.0)]);
    // a phrase never protects a typo: correction ignores the tables
    for _ in 0..5 {
        e.learn_phrases("we went to teh", false, None);
    }
    assert!(e.phrases().followers("", "to").iter().all(|(w, _)| w != "teh"));
}
