//! The reviewer end to end over the real engine data (data/build/bin) and a scripted language
//! model: which words get a look, which never do (names, gated fields, ALL-CAPS), and that the
//! decision follows the model only by a clear margin. Skipped when the data files are absent
//! (they are built by build-data, not kept in git).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use engine::{DataSet, Engine, FieldKind, Params};
use sentence::{Config, Env, Fix, Kind, Lm, Reviewer, Token};

/// A model that knows a log-probability per word (everything else: -5) and nothing of context.
struct ScriptLm {
    ids: RefCell<HashMap<String, Token>>,
    scores: HashMap<&'static str, f32>,
    calls: usize,
}

impl ScriptLm {
    fn new(scores: &[(&'static str, f32)]) -> ScriptLm {
        ScriptLm { ids: RefCell::new(HashMap::new()), scores: scores.iter().copied().collect(), calls: 0 }
    }
}

impl Lm for ScriptLm {
    fn tokenize(&self, text: &str) -> Vec<Token> {
        let mut ids = self.ids.borrow_mut();
        text.split_whitespace()
            .map(|w| {
                let key = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
                let next = ids.len() as Token + 1;
                *ids.entry(key).or_insert(next)
            })
            .collect()
    }

    fn score(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        assert!(!prefix.is_empty());
        self.calls += 1;
        let ids = self.ids.borrow();
        let word_of = |t: Token| ids.iter().find(|(_, v)| **v == t).map(|(k, _)| k.as_str()).unwrap_or("");
        Ok(variants.iter().map(|v| v.iter().map(|t| self.scores.get(word_of(*t)).copied().unwrap_or(-5.0)).collect()).collect())
    }

    fn start_token(&self) -> Token {
        0
    }
}

fn engine() -> Option<Engine> {
    let bin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("data").join("build").join("bin");
    match DataSet::load(&bin) {
        Ok(data) => {
            let mut e = Engine::new(data, Params::default());
            e.on_session_start();
            Some(e)
        }
        Err(e) => {
            eprintln!("skipped: no engine data in {} ({e})", bin.display());
            None
        }
    }
}

fn en() -> Env<'static> {
    Env { p_fr_prior: Some(0.2), ..Env::default() }
}

fn fr() -> Env<'static> {
    Env { p_fr_prior: Some(0.8), ..Env::default() }
}

fn all(engine: &Engine, scores: &[(&'static str, f32)], text: &str, env: &Env) -> (Vec<Fix>, usize) {
    let mut r = Reviewer::new(ScriptLm::new(scores), Config::default());
    let fixes = r.review_all(engine, text, env);
    (fixes, r.lm().calls)
}

/// The fixes and the indices of the words the model was asked about.
fn looked(engine: &Engine, scores: &[(&'static str, f32)], text: &str, env: &Env) -> (Vec<Fix>, Vec<usize>) {
    let mut r = Reviewer::new(ScriptLm::new(scores), Config::default());
    let fixes = r.review_all(engine, text, env);
    (fixes, r.looks.iter().map(|l| l.word_index).collect())
}

/// The candidates offered for word `i`.
fn offered(engine: &Engine, text: &str, i: usize, env: &Env) -> Vec<(String, Kind)> {
    let mut r = Reviewer::new(ScriptLm::new(&[]), Config::default());
    r.review_all(engine, text, env);
    r.looks.iter().find(|l| l.word_index == i).map(|l| l.candidates.iter().map(|c| (c.to.clone(), c.kind)).collect()).unwrap_or_default()
}

fn pairs(fixes: &[Fix]) -> Vec<(usize, &str, &str)> {
    fixes.iter().map(|f| (f.word_index, f.from.as_str(), f.to.as_str())).collect()
}

#[test]
fn a_confusable_word_changes_when_the_model_is_sure() {
    let Some(e) = engine() else { return };
    let (fixes, _) = all(&e, &[("their", -18.0), ("there", -3.0), ("they're", -12.0)], "I think their is a problem here.", &en());
    assert_eq!(pairs(&fixes), [(2, "their", "there")]);
    assert_eq!(fixes[0].kind, Kind::Set);
    assert!(fixes[0].margin > 0.0);
    assert_eq!(&"I think their is a problem here."[fixes[0].start..fixes[0].end], "their");
}

#[test]
fn a_small_lead_changes_nothing() {
    let Some(e) = engine() else { return };
    let (fixes, calls) = all(&e, &[("their", -6.0), ("there", -3.0)], "I think their is a problem here.", &en());
    assert!(fixes.is_empty());
    assert!(calls >= 1, "the word was looked at");
}

#[test]
fn the_sentence_capital_is_kept() {
    let Some(e) = engine() else { return };
    let (fixes, _) = all(&e, &[("their", -18.0), ("there", -3.0), ("its", -18.0), ("it's", -3.0)], "Their is a problem. Its late.", &en());
    assert_eq!(pairs(&fixes), [(0, "Their", "There"), (4, "Its", "It's")]);
}

#[test]
fn a_capital_inside_a_sentence_is_never_looked_at() {
    let Some(e) = engine() else { return };
    // the model would love to change every one of them
    let scores = [("their", -30.0), ("there", -1.0), ("then", -30.0), ("than", -1.0), ("your", -30.0), ("you're", -1.0)];
    let (fixes, words) = looked(&e, &scores, "We met Their and Then at Your place", &en());
    assert!(fixes.is_empty(), "{fixes:?}");
    assert!(!words.iter().any(|w| [2, 4, 6].contains(w)), "{words:?}");
}

#[test]
fn gated_fields_and_shapes_are_never_looked_at() {
    let Some(e) = engine() else { return };
    let scores = [("their", -30.0), ("there", -1.0), ("its", -30.0), ("it's", -1.0)];
    for field in [FieldKind::Password, FieldKind::Code, FieldKind::UrlBar] {
        let env = Env { field, ..en() };
        let (fixes, calls) = all(&e, &scores, "I think their is a problem here.", &env);
        assert!(fixes.is_empty() && calls == 0, "{field:?}");
    }
    // ALL-CAPS, inner capitals, digits
    let (fixes, words) = looked(&e, &scores, "so THEIR and ITS and tHeir and their2 stay", &en());
    assert!(fixes.is_empty(), "{fixes:?}");
    assert!(!words.iter().any(|w| [1, 3, 5, 6].contains(w)), "{words:?}");
}

#[test]
fn an_unknown_word_takes_the_engine_candidate_the_model_prefers() {
    let Some(e) = engine() else { return };
    let scores = [("tha", -25.0), ("that", -2.0), ("than", -9.0), ("the", -8.0)];
    let (fixes, _) = all(&e, &scores, "it doesn't feel tha good.", &en());
    assert_eq!(pairs(&fixes), [(3, "tha", "that")]);
    // two candidates the model cannot tell apart: doubt, nothing happens
    let scores = [("tha", -25.0), ("that", -2.0), ("than", -2.5), ("the", -8.0)];
    let (fixes, _) = all(&e, &scores, "it doesn't feel tha good.", &en());
    assert!(fixes.is_empty());
}

#[test]
fn the_verb_after_a_subject_can_take_its_s() {
    let Some(e) = engine() else { return };
    let (fixes, _) = all(&e, &[("start", -15.0), ("starts", -3.0)], "today it start to work again.", &en());
    assert_eq!(pairs(&fixes), [(2, "start", "starts")]);
    assert_eq!(fixes[0].kind, Kind::Agreement);
    // no subject before it: the agreement rule proposes nothing, and the family's number form
    // goes too: nothing before it says singular or plural (numcue.rs)
    let kinds = offered(&e, "a good start today", 2, &en());
    assert!(!kinds.iter().any(|k| k.1 == Kind::Agreement || k.1 == Kind::Number), "{kinds:?}");
}

#[test]
fn french_words_are_weighed_in_french_text_only() {
    let Some(e) = engine() else { return };
    let scores = [("a", -15.0), ("à", -2.0), ("manger", -15.0), ("mangé", -3.0)];
    // "il a": the verb after its subject is kept; "manger" after it is the engine's (its
    // participle rule makes it "mangé" at the space), so the look leaves it; the second "a" is
    // the preposition
    let (fixes, _) = all(&e, &scores, "Hier il a manger une pomme puis il est allé a la maison avec nous.", &fr());
    assert_eq!(pairs(&fixes), [(10, "a", "à")]);
    let mut ctx = engine::Context::new("Hier il a ", "manger");
    ctx.p_fr_prior = Some(0.7);
    assert_eq!(e.decide(&ctx).text(), Some("mangé"));
    // English text: "a" is the article, whatever the model says
    let (fixes, _) = all(&e, &scores, "Yesterday he found a good place to eat with his friends.", &en());
    assert!(fixes.is_empty());
}

#[test]
fn review_looks_at_one_word_per_boundary_and_at_the_tail_when_the_sentence_ends() {
    let Some(e) = engine() else { return };
    let scores = [("start", -15.0), ("starts", -3.0), ("their", -18.0), ("there", -3.0)];
    let mut r = Reviewer::new(ScriptLm::new(&scores), Config::default());
    // "start" has one word after it: not yet
    assert!(r.review(&e, "today it start to", &en(), false).is_empty());
    // two words after it: now
    let fixes = r.review(&e, "today it start to work", &en(), false);
    assert_eq!(pairs(&fixes), [(2, "start", "starts")]);
    // the sentence ends: its last words are looked at without waiting
    let fixes = r.review(&e, "today it starts to work over their.", &en(), false);
    assert_eq!(pairs(&fixes), [(6, "their", "there")]);
    // a pause (flush) does the same for an unfinished sentence
    assert!(r.review(&e, "we went over their", &en(), false).is_empty());
    let fixes = r.review(&e, "we went over their", &en(), true);
    assert_eq!(pairs(&fixes), [(3, "their", "there")]);
}

#[test]
fn a_known_word_gets_its_other_forms() {
    let Some(e) = engine() else { return };
    // the engine's own fix of a typo is a known word like any other: "verifies" for "verify"
    let (fixes, _) = all(&e, &[("verifies", -15.0), ("verify", -3.0)], "I will verifies the numbers today.", &en());
    assert_eq!(pairs(&fixes), [(2, "verifies", "verify")]);
    assert_eq!(fixes[0].kind, Kind::Number);
    let forms = offered(&e, "yesterday I walk to school", 2, &en());
    // (`I walks` is never offered: I takes the plain form; `walking` needs a be before it;
    // `walked` has `yesterday`, numcue.rs)
    assert_eq!(forms.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["walked"], "{forms:?}");
    assert_eq!(forms[0].1, Kind::VerbForm);
    assert!(offered(&e, "we have went there", 2, &en()).contains(&("gone".to_string(), Kind::VerbForm)));
    assert!(offered(&e, "the people is here", 2, &en()).contains(&("are".to_string(), Kind::Number)));
    // function words and look-alikes have no family; a name never gets a look
    assert!(offered(&e, "it was his even then", 2, &en()).is_empty());
    assert!(offered(&e, "it was his even then", 3, &en()).is_empty());
    assert!(offered(&e, "we saw Walks there", 2, &en()).is_empty());
    // a small lead changes nothing
    let (fixes, _) = all(&e, &[("verifies", -6.0), ("verify", -3.0)], "I need to verifies the numbers today.", &en());
    assert!(fixes.is_empty());
}

#[test]
fn a_and_an_follow_the_next_word() {
    let Some(e) = engine() else { return };
    assert_eq!(offered(&e, "I ate a apple today", 2, &en()), [("an".to_string(), Kind::Set)]);
    assert_eq!(offered(&e, "I ate an pear today", 2, &en()), [("a".to_string(), Kind::Set)]);
    assert!(offered(&e, "I ate a pear today", 2, &en()).is_empty());
    assert!(offered(&e, "I ate an apple today", 2, &en()).is_empty());
    assert_eq!(offered(&e, "I waited a hour today", 2, &en()), [("an".to_string(), Kind::Set)]);
    assert_eq!(offered(&e, "I met an user today", 2, &en()), [("a".to_string(), Kind::Set)]);
    assert!(offered(&e, "I waited an hour today", 2, &en()).is_empty());
    assert!(offered(&e, "I met a user today", 2, &en()).is_empty());
}

#[test]
fn french_words_get_their_other_forms_in_french_text_only() {
    let Some(e) = engine() else { return };
    let (fixes, _) = all(&e, &[("enfant", -15.0), ("enfants", -3.0)], "Hier les enfant jouaient dans le jardin de la maison.", &fr());
    assert_eq!(pairs(&fixes), [(2, "enfant", "enfants")]);
    assert_eq!(fixes[0].kind, Kind::Accord);
    let forms = offered(&e, "Hier les enfants mange dans le jardin de la maison.", 3, &fr());
    assert!(forms.contains(&("mangent".to_string(), Kind::Conjugation)), "{forms:?}");
    let forms = offered(&e, "Hier ma sœur est allé dans le jardin de la maison.", 4, &fr());
    assert!(forms.contains(&("allée".to_string(), Kind::Gender)), "{forms:?}");
    // French switched off: no look at all in French text
    let mut cfg = Config::default();
    cfg.candidates.french = false;
    let mut r = Reviewer::new(ScriptLm::new(&[("enfant", -15.0), ("enfants", -3.0)]), cfg);
    assert!(r.review_all(&e, "Hier les enfant jouaient dans le jardin de la maison.", &fr()).is_empty());
    assert_eq!(r.lm().calls, 0);
}

#[test]
fn the_engine_reads_the_next_word_for_a_dropped_letter() {
    let Some(e) = engine() else { return };
    let decide = |before: &str, word: &str, after: &str| {
        let mut ctx = engine::Context::new(before, word);
        ctx.p_fr_prior = Some(0.1);
        ctx.after = after;
        e.decide(&ctx).text().map(str::to_string)
    };
    // two one-slip readings close in score: the pairs on both sides pick the rarer one
    // (`the her` is rare, `take her` is not) ...
    assert_eq!(decide("obviously ", "tke", "her to the vet").as_deref(), Some("take"));
    assert_eq!(decide("Underrated comment, ", "tae", "my upvote").as_deref(), Some("take"));
    // ... and never push a word towards the more frequent one (`fom` is not `for`)
    assert_ne!(decide("a letter ", "fom", "the bank").as_deref(), Some("for"));
    // the slang `cus` (because) is left
    assert_eq!(decide("I left early ", "cus", "I was tired"), None);
}

#[test]
fn a_bare_contraction_is_read_from_its_grammar_not_guessed() {
    let Some(e) = engine() else { return };
    let decide = |before: &str, word: &str, after: &str| {
        let mut ctx = engine::Context::new(before, word);
        ctx.p_fr_prior = Some(0.1);
        ctx.after = after;
        e.decide(&ctx).text().map(str::to_string)
    };
    let mut bad = Vec::new();
    // where only the pronoun fits
    for (before, word, after, want) in [
        ("and ", "Ive", "never seen it", "I've"),
        ("I think ", "Ive", "been there before", "I've"),
        ("honestly ", "Ive", "got no idea", "I've"),
        ("the best movie ", "Ive", "ever watched", "I've"),
        ("yesterday ", "Im", "so tired", "I'm"),
        ("not sure ", "Im", "going tonight", "I'm"),
        ("tell him ", "Ill", "call back later", "I'll"),
        ("ok so ", "Id", "love to come", "I'd"),
        ("maybe ", "ill", "just stay home", "I'll"),
        ("tomorrow ", "id", "like to go", "I'd"),
        ("he said ", "hell", "be late tonight", "he'll"),
        ("I hope ", "shell", "be fine", "she'll"),
        ("let me know and ", "well", "be there", "we'll"),
        ("come on ", "lets", "go now", "let's"),
        ("and of course ", "wed", "love to see you", "we'd"),
    ] {
        let got = decide(before, word, after);
        if got.as_deref() != Some(want) {
            bad.push(format!("{before}[{word}] {after} -> {got:?}, want {want}"));
        }
    }
    // a name or the word itself
    for (before, word, after) in [
        ("designed by Jony ", "Ive", "and his team"),
        ("an interview with ", "Ive", "about design"),
        ("Mr ", "Ive", "said that"),
        ("we sent the ", "Id", "card yesterday"),
        ("send me an ", "im", "when you can"),
        ("she has been very ", "ill", "for weeks"),
        ("he was critically ", "ill", "in hospital"),
        ("the long term ", "ill", "health of"),
        ("your user ", "id", "is wrong"),
        ("what the ", "hell", "is that"),
        ("it went to ", "hell", "after that"),
        ("found a ", "shell", "on the beach"),
        ("it works ", "well", "for me"),
        ("we might as ", "well", "go home"),
        ("this app ", "lets", "you share files"),
        ("they got ", "wed", "in June"),
        ("bereavement, ", "ill", "health or death"),
        ("critics call him crazy, ", "ill", "prepared and reckless"),
        ("sleazy but ", "well", "put together"),
        ("But that, ", "Ive", "said, would be selfish"),
    ] {
        let got = decide(before, word, after);
        if got.is_some() {
            bad.push(format!("{before}[{word}] {after} -> {got:?}, want it left"));
        }
    }
    // the name, once written as one, stays one in the same text
    let got = decide("Jony Ive left Apple in 2019, and later ", "Ive", "started a firm");
    if got.is_some() {
        bad.push(format!("name seen earlier -> {got:?}"));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A scripted model that tells `too.` from `too` (`ScriptLm` drops the punctuation).
struct EndLm {
    ids: RefCell<HashMap<String, Token>>,
    scores: HashMap<&'static str, f32>,
}

impl Lm for EndLm {
    fn tokenize(&self, text: &str) -> Vec<Token> {
        let mut ids = self.ids.borrow_mut();
        text.split_whitespace()
            .map(|w| {
                let next = ids.len() as Token + 1;
                *ids.entry(w.to_lowercase()).or_insert(next)
            })
            .collect()
    }

    fn score(&mut self, _prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        let ids = self.ids.borrow();
        let word_of = |t: Token| ids.iter().find(|(_, v)| **v == t).map(|(k, _)| k.as_str()).unwrap_or("");
        Ok(variants.iter().map(|v| v.iter().map(|t| self.scores.get(word_of(*t)).copied().unwrap_or(-5.0)).collect()).collect())
    }

    fn start_token(&self) -> Token {
        0
    }
}

#[test]
fn at_an_open_end_a_dictionary_word_changes_only_if_it_also_would_before_a_full_stop() {
    let Some(e) = engine() else { return };
    let run = |scores: &[(&'static str, f32)], text: &str| {
        let mut r = Reviewer::new(EndLm { ids: RefCell::new(HashMap::new()), scores: scores.iter().copied().collect() }, Config::default());
        let fixes = r.review(&e, text, &en(), true);
        fixes.iter().map(|f| (f.from.clone(), f.to.clone())).collect::<Vec<_>>()
    };
    // `upgrading too`: the model would rather go on with `to …`; as a finished sentence, `too`
    // is the better word: left
    let open_only = [("too", -12.0), ("to", -3.0), ("too.", -3.0), ("to.", -12.0)];
    assert!(run(&open_only, "I am thinking about upgrading too").is_empty());
    // the same lead with the full stop typed is no open end: the usual rule
    assert_eq!(run(&[("too.", -12.0), ("to.", -3.0)], "I am thinking about upgrading too."), [("too".to_string(), "to".to_string())]);
    // `we went over their`: `there` wins both ways
    let both = [("their", -15.0), ("there", -3.0), ("their.", -15.0), ("there.", -3.0)];
    assert_eq!(run(&both, "we went over their"), [("their".to_string(), "there".to_string())]);
    // with the second reading off, the first case changes
    let mut r = Reviewer::new(EndLm { ids: RefCell::new(HashMap::new()), scores: open_only.iter().copied().collect() }, Config { open_end_min: f32::NEG_INFINITY, ..Config::default() });
    assert_eq!(r.review(&e, "I am thinking about upgrading too", &en(), true).len(), 1);
}

/// A scripted model with other scores at the second reading (`Lm::score_aside`).
struct TwoLm {
    first: ScriptLm,
    second: HashMap<&'static str, f32>,
    asides: usize,
}

impl Lm for TwoLm {
    fn tokenize(&self, text: &str) -> Vec<Token> {
        self.first.tokenize(text)
    }

    fn score(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        self.first.score(prefix, variants)
    }

    fn score_aside(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        self.asides += 1;
        // (the other opening line, then the sentence up to the word)
        assert!(prefix.len() > 1);
        assert_eq!(variants.len(), 2, "the typed text and the winner");
        let ids = self.first.ids.borrow();
        let word_of = |t: Token| ids.iter().find(|(_, v)| **v == t).map(|(k, _)| k.as_str()).unwrap_or("");
        Ok(variants.iter().map(|v| v.iter().map(|t| self.second.get(word_of(*t)).copied().unwrap_or(-5.0)).collect()).collect())
    }

    fn start_token(&self) -> Token {
        0
    }
}

#[test]
fn a_change_must_hold_at_the_second_reading() {
    let Some(e) = engine() else { return };
    let text = "I think their is a problem here.";
    let first = [("their", -18.0), ("there", -3.0)];
    let run = |second: &[(&'static str, f32)], cfg: Config| {
        let mut r = Reviewer::new(TwoLm { first: ScriptLm::new(&first), second: second.iter().copied().collect(), asides: 0 }, cfg);
        let fixes = r.review_all(&e, text, &en());
        (fixes.len(), r.lm().asides, r.looks.iter().find(|l| l.word_index == 2).and_then(|l| l.second))
    };
    // read as casual text the two are even: no change
    let (fixes, asides, lead) = run(&[("their", -5.0), ("there", -5.0)], Config::default());
    assert_eq!((fixes, asides), (0, 1));
    assert_eq!(lead, Some(0.0));
    // a smaller lead than the first reading asks is enough there (5 - 4)
    assert_eq!(run(&[("their", -5.0), ("there", -3.5)], Config::default()).0, 1);
    // off: the first reading decides alone, and nothing is read twice
    let (fixes, asides, lead) = run(&[("their", -5.0), ("there", -5.0)], Config { second_slack: f32::INFINITY, ..Config::default() });
    assert_eq!((fixes, asides, lead), (1, 0, None));
}
