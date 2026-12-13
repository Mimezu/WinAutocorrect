//! End to end on the fixtures: the names of 02 §4.2 (Thrallmar, Kael'thas, mosiac -> mosaic,
//! Veyrith, Thorne at a sentence start), the gates, the casing rules, accents, splits, user
//! lists and the revert rules, through `Engine::decide` on a lexicon built from
//! tests/fixtures/*.tsv exactly as build-data would build it.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;

use engine::context::{Context, Decision, FieldKind, Kind, Reason, TypingStats};
use engine::dataset::{BuildOptions, DataSet, build};
use engine::eval::{Options, TestSet};
use engine::{Engine, Layout, Params, RevertOutcome, token_hash};

static BIN: OnceLock<PathBuf> = OnceLock::new();

fn bin_dir() -> &'static PathBuf {
    BIN.get_or_init(|| {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures");
        let out = std::env::temp_dir().join(format!("winautocorrect-engine-fixtures-{}", std::process::id()));
        build(&fixtures, &out, &BuildOptions::default()).expect("fixtures build");
        out
    })
}

fn engine() -> Engine {
    let data = DataSet::load(bin_dir()).expect("fixtures load");
    let mut e = Engine::new(data, Params::default());
    e.on_session_start();
    e
}

fn text(d: &Decision) -> Option<&str> {
    d.text()
}

fn decide(e: &Engine, before: &str, typed: &str) -> Decision {
    e.decide(&Context::new(before, typed))
}

fn fixed(e: &Engine, before: &str, typed: &str) -> String {
    match decide(e, before, typed) {
        Decision::Replace { text, .. } => text,
        Decision::Leave => typed.to_string(),
    }
}

// --- the names of 02 §4.2 --------------------------------------------------------------------

#[test]
fn thrallmar_mid_sentence_has_no_candidates_and_stays() {
    let e = engine();
    assert_eq!(decide(&e, "We met in ", "Thrallmar"), Decision::Leave);
    assert_eq!(decide(&e, "we met in ", "thrallmar"), Decision::Leave);
}

#[test]
fn kaelthas_is_stopped_by_the_apostrophe_gate() {
    let e = engine();
    assert_eq!(decide(&e, "Then ", "Kael'thas"), Decision::Leave);
    assert_eq!(decide(&e, "Then ", "Kael’thas"), Decision::Leave);
}

#[test]
fn mosiac_becomes_mosaic_and_the_forced_casing_makes_it_capital() {
    let mut e = engine();
    assert_eq!(fixed(&e, "I like the ", "mosiac"), "mosaic");
    e.personal_mut().load_user_list("Mosaic!\n");
    assert_eq!(fixed(&e, "I like the ", "mosiac"), "Mosaic");
    assert_eq!(fixed(&e, "I like ", "mosaic"), "Mosaic", "forced casing fires on the known word too");
    assert_eq!(decide(&e, "I like ", "MOSAIC"), Decision::Leave, "shouting is the user's");
}

#[test]
fn veyrith_is_far_from_everything_and_stays() {
    let e = engine();
    assert_eq!(decide(&e, "I met ", "Veyrith"), Decision::Leave);
    assert_eq!(decide(&e, "", "Veyrith"), Decision::Leave);
}

#[test]
fn thorne_at_a_sentence_start_is_the_documented_hard_case_and_reverts_make_it_stick() {
    let mut e = engine();
    // mid-sentence, capitalised, typed in one go (the app always has the stats): protected
    let mut mid = Context::new("I saw ", "Thorne");
    mid.stats = Some(TypingStats::default());
    assert_eq!(e.decide(&mid), Decision::Leave);
    // the hard case: a fresh window, sentence start. Either outcome is allowed; the cost is bounded.
    let first = decide(&e, "", "Thorne");
    if let Decision::Replace { text, .. } = &first {
        assert_eq!(text, "Throne");
        // one revert: the session remembers it
        assert_eq!(e.on_revert("Thorne", "Throne"), RevertOutcome::Session);
        assert_eq!(decide(&e, "", "Thorne"), Decision::Leave);
        e.on_session_start();
        // second revert, any session: permanent
        assert_eq!(e.on_revert("Thorne", "Throne"), RevertOutcome::Learned("Thorne".into()));
        e.on_session_start();
        assert_eq!(decide(&e, "", "Thorne"), Decision::Leave);
    }
    // seen before in the window: never touched
    let w: HashSet<u64> = ["Thorne", "Hellfire"].iter().map(|s| token_hash(s)).collect();
    let mut ctx = Context::new("", "Thorne");
    ctx.window_words = Some(&w);
    assert_eq!(e.decide(&ctx), Decision::Leave);
}

#[test]
fn typing_alone_teaches_nothing_by_default() {
    let mut e = engine();
    for _ in 0..6 {
        e.on_word_typed("tyo", Some(TypingStats::default()), Some("Claude"));
    }
    assert!(!e.personal().is_user_or_learned_word("tyo"));
    let (_, trace) = e.explain(&Context::new("the app ", "tyo"));
    assert!(!matches!(trace.gate, Some(engine::gates::Gate::PersonalWord | engine::gates::Gate::SessionWord | engine::gates::Gate::AppWord)), "{:?}", trace.gate);
    // a word learned that way before is dropped at the next session start; an undone one stays
    e.personal_mut().add_learned("tyo", engine::personal::Source::ConfidentUse, false, None, 0);
    e.personal_mut().add_learned("Thorne", engine::personal::Source::Reverted, false, None, 0);
    e.on_session_start();
    assert!(!e.personal().is_user_or_learned_word("tyo"));
    assert!(e.personal().is_user_or_learned_word("thorne"));
}

#[test]
fn a_name_typed_once_confidently_is_protected_the_second_time() {
    let mut e = engine();
    let mut p = e.params().clone();
    p.learn_from_typing = true;
    e.set_params(p);
    e.on_word_typed("Thorne", Some(TypingStats::default()), None);
    assert_eq!(decide(&e, "I saw ", "Thorne"), Decision::Leave);
    e.on_word_typed("Thorne", Some(TypingStats::default()), None);
    assert_eq!(decide(&e, "", "Thorne"), Decision::Leave, "two sightings: a hard stop");
}

// --- typos -------------------------------------------------------------------------------------

#[test]
fn common_typos_are_fixed_with_the_sentence_capital() {
    let e = engine();
    assert_eq!(fixed(&e, "I went to ", "teh"), "the");
    assert_eq!(fixed(&e, "", "Teh"), "The");
    assert_eq!(fixed(&e, "Done. ", "teh"), "The");
    assert_eq!(fixed(&e, "I ", "beleive"), "believe");
    assert_eq!(fixed(&e, "I ", "recieve"), "receive");
    assert_eq!(fixed(&e, "", "helllo"), "Hello");
    assert_eq!(fixed(&e, "say ", "helo"), "hello");
    let d = decide(&e, "I went to ", "teh");
    match d {
        Decision::Replace { kind, reason, confidence, .. } => {
            assert_eq!(kind, Kind::Typo);
            assert_eq!(reason, Reason::Distance1);
            assert!(confidence > 0.0 && confidence <= 1.0);
        }
        Decision::Leave => panic!("teh must be fixed"),
    }
}

#[test]
fn a_missing_space_is_split_when_the_bigram_is_attested() {
    let e = engine();
    assert_eq!(fixed(&e, "", "thequick"), "The quick");
    assert_eq!(fixed(&e, "the ", "quickbrown"), "quick brown");
}

#[test]
fn wrapping_punctuation_is_kept() {
    let e = engine();
    assert_eq!(fixed(&e, "I went to ", "(teh"), "(the");
    assert_eq!(fixed(&e, "I went to ", "teh)"), "the)");
    assert_eq!(fixed(&e, "I went to ", "\"teh\""), "\"the\"");
}

#[test]
fn a_nosuggest_word_is_never_offered() {
    let e = engine();
    // "dumbo" has fpm 0 and "dumb" is nosuggest, so "dumv" finds nothing worth suggesting
    assert_eq!(decide(&e, "that is ", "dumv"), Decision::Leave);
}

// --- accents -------------------------------------------------------------------------------

#[test]
fn french_accents_are_restored_also_after_an_elision() {
    let e = engine();
    assert_eq!(fixed(&e, "Je vais à l'", "ecole"), "école");
    assert_eq!(fixed(&e, "Je vais à ", "l'ecole"), "l'école");
    assert_eq!(fixed(&e, "Je vais à ", "l’ecole"), "l’école");
    assert_eq!(fixed(&e, "Je vais à ", "L'ecole"), "L'école", "the capital belongs to the elision");
    assert_eq!(fixed(&e, "je suis ", "deja"), "déjà");
    assert_eq!(fixed(&e, "il a ", "ete"), "été");
    assert_eq!(fixed(&e, "il faut ", "etre"), "être");
    assert_eq!(fixed(&e, "mon ", "coeur"), "cœur");
    let d = decide(&e, "Je vais à l'", "ecole");
    assert!(matches!(d, Decision::Replace { kind: Kind::Accent, reason: Reason::AccentSkeleton, .. }), "{d:?}");
}

#[test]
fn two_letter_accent_words_need_a_french_context() {
    let e = engine();
    assert_eq!(fixed(&e, "je pense que ", "ca"), "ça");
    assert_eq!(decide(&e, "I went to ", "ca"), Decision::Leave);
}

#[test]
fn ambiguous_skeletons_are_left_alone() {
    let e = engine();
    // élève / élevé share a skeleton and neither is far more likely here
    assert_eq!(decide(&e, "il est ", "eleve"), Decision::Leave);
}

// --- known words and language blending ------------------------------------------------------

#[test]
fn a_known_word_in_either_language_is_never_respelled() {
    let e = engine();
    assert_eq!(decide(&e, "I have a ", "pain"), Decision::Leave);
    assert_eq!(decide(&e, "le ", "chat"), Decision::Leave);
    assert_eq!(decide(&e, "I love my ", "car"), Decision::Leave);
    assert_eq!(decide(&e, "I went to the ", "throne"), Decision::Leave);
}

#[test]
fn candidates_from_the_weak_language_are_dropped_in_a_clear_context() {
    let e = engine();
    // "te" could be "the" (EN) or... the English sentence wins
    assert_eq!(fixed(&e, "I went to the ", "schol"), "school");
    assert_eq!(fixed(&e, "je vais à l'", "ecolr"), "école");
}

// --- capitals ----------------------------------------------------------------------------------

#[test]
fn sentence_starts_english_i_two_capitals_and_caps_lock() {
    let e = engine();
    assert_eq!(fixed(&e, "Done. ", "hello"), "Hello");
    assert_eq!(fixed(&e, "first line\n", "hello"), "Hello");
    assert_eq!(fixed(&e, "", "hello"), "Hello");
    assert_eq!(decide(&e, "e.g. ", "hello"), Decision::Leave);
    assert_eq!(decide(&e, "note: ", "hello"), Decision::Leave);
    assert_eq!(decide(&e, "Dr. ", "hello"), Decision::Leave);
    assert_eq!(decide(&e, "see foo.rs. ", "hello"), Decision::Leave);
    assert_eq!(fixed(&e, "I think ", "i"), "I");
    assert_eq!(fixed(&e, "I think ", "i'm"), "I'm");
    assert_eq!(decide(&e, "je pense que ", "i"), Decision::Leave, "no English I in French");
    assert_eq!(fixed(&e, "I saw ", "THe"), "The");
    assert_eq!(decide(&e, "I saw ", "THrallmar"), Decision::Leave);
    let mut ctx = Context::new("I saw ", "hELLO");
    ctx.caps_lock = true;
    assert_eq!(text(&e.decide(&ctx)), Some("Hello"));
    let mut ctx = Context::new("Done. ", "hello");
    ctx.caps_lock = true;
    assert_eq!(e.decide(&ctx), Decision::Leave, "caps lock on: no casing changes");
    assert_eq!(decide(&e, "I saw ", "hELLO"), Decision::Leave, "without caps lock the mixed shape is a gate");
}

#[test]
fn chat_continuation_lines_are_not_capitalised() {
    let e = engine();
    assert_eq!(decide(&e, "I was there\n", "and"), Decision::Leave);
    assert_eq!(fixed(&e, "I was there.\n", "and"), "And");
}

#[test]
fn dictionary_casing_and_the_french_lowercase_class() {
    let e = engine();
    assert_eq!(fixed(&e, "I live in ", "paris"), "Paris");
    assert_eq!(fixed(&e, "see you ", "monday"), "Monday");
    assert_eq!(decide(&e, "on se voit ", "lundi"), Decision::Leave);
    assert_eq!(decide(&e, "je parle ", "français"), Decision::Leave);
    assert_eq!(decide(&e, "I can ", "polish"), Decision::Leave, "polish/Polish: the lowercase word exists");
    assert_eq!(decide(&e, "en ", "mars"), Decision::Leave, "mars (month) is fr_lower");
    assert_eq!(decide(&e, "I live in ", "Paris"), Decision::Leave);
    assert_eq!(decide(&e, "I live in ", "PARIS"), Decision::Leave, "never lowered");
}

#[test]
fn existing_capitals_are_never_lowered() {
    let e = engine();
    for w in ["Hello", "HELLO", "HeLLo", "École", "Lundi"] {
        let d = decide(&e, "I said ", w);
        if let Decision::Replace { text, .. } = &d {
            assert!(text.chars().filter(|c| c.is_uppercase()).count() >= w.chars().filter(|c| c.is_uppercase()).count(), "{w} -> {text}");
        }
    }
}

// --- gates -------------------------------------------------------------------------------------

#[test]
fn every_hard_gate_leaves_the_word() {
    let e = engine();
    for (before, w) in [
        ("see ", "v2"),
        ("see ", "foo_bar"),
        ("see ", "@handle"),
        ("see ", "#tag"),
        ("see ", "a/b"),
        ("see ", "C:\\x"),
        ("see ", "foo.bar"),
        ("see ", "Kael'thas"),
        ("see ", "BridgeControl"),
        ("see ", "iOS"),
        ("see ", "MKO"),
        ("see ", "NASA"),
        ("see ", "teh@x"),
        ("see ", "ok"),
        ("run `", "teh"),
        ("    ", "teh"),
        ("he said \"", "teh"),
        ("Hello Dr ", "teh"),
        ("Lord ", "teh"),
    ] {
        assert_eq!(decide(&e, before, w), Decision::Leave, "{before:?} {w:?}");
    }
    for field in [FieldKind::Code, FieldKind::UrlBar, FieldKind::Password] {
        let mut ctx = Context::new("I went to ", "teh");
        ctx.field = field;
        assert_eq!(e.decide(&ctx), Decision::Leave, "{field:?}");
    }
}

#[test]
fn the_window_the_session_the_app_and_the_lists_protect() {
    let mut e = engine();
    let w: HashSet<u64> = [token_hash("teh")].into_iter().collect();
    let mut ctx = Context::new("I went to ", "teh");
    ctx.window_words = Some(&w);
    assert_eq!(e.decide(&ctx), Decision::Leave, "in the window");
    assert_eq!(fixed(&e, "I went to ", "teh"), "the");
    e.personal_mut().load_user_list("teh\n");
    assert_eq!(decide(&e, "I went to ", "teh"), Decision::Leave, "in the user list");
    let mut e = engine();
    e.personal_mut().add_app_word("Discord.exe", "teh", &Params::default());
    let mut ctx = Context::new("I went to ", "teh");
    ctx.app = Some("Discord.exe");
    assert_eq!(e.decide(&ctx), Decision::Leave, "in the app lexicon");
    ctx.app = Some("Wow.exe");
    assert!(e.decide(&ctx).is_replace());
    e.personal_mut().set_group("chat", &["Discord.exe", "Wow.exe"]);
    assert_eq!(e.decide(&ctx), Decision::Leave, "grouped apps protect each other");
}

#[test]
fn corpus_frequent_unknown_words_are_left_alone() {
    let e = engine();
    // "discord" is in unigrams_en with 40/100000 = 400 fpm but not in the lexicon
    assert_eq!(decide(&e, "on ", "discord"), Decision::Leave);
}

// --- user rules --------------------------------------------------------------------------------

#[test]
fn user_rules_replace_before_anything_else() {
    let mut e = engine();
    e.personal_mut().load_user_list("pcq => parce que\nteh => the\n");
    assert_eq!(fixed(&e, "", "pcq"), "Parce que");
    assert_eq!(fixed(&e, "c'est ", "pcq"), "parce que");
    let d = decide(&e, "I went to ", "teh");
    assert!(matches!(d, Decision::Replace { kind: Kind::Rule, reason: Reason::UserRule, confidence, .. } if confidence == 1.0), "{d:?}");
}

// --- the boundary as a lookup ------------------------------------------------------------------

#[test]
fn on_letter_then_at_boundary_gives_the_same_answer() {
    let e = engine();
    let ctx = Context::new("I went to ", "teh");
    let prepared = e.on_letter(&ctx);
    assert_eq!(e.at_boundary(&prepared, &ctx), e.decide(&ctx));
    let other = Context::new("I went to ", "tehe");
    assert_eq!(e.at_boundary(&prepared, &other), e.decide(&other));
}

// --- the harness on the fixture test set ----------------------------------------------------

#[test]
fn the_eval_harness_scores_the_fixture_set() {
    let mut e = engine();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("eval");
    let set = TestSet::load(&[dir]).unwrap();
    assert!(!set.is_empty());
    let mut errors = Vec::new();
    let (per_file, total) = set.run(&mut e, &Options::default(), &mut errors);
    assert_eq!(per_file.len(), 2);
    assert_eq!(total.names_seen_mangled, 0, "{errors:#?}");
    assert_eq!(total.false_corrections, 0, "{errors:#?}");
    assert!(total.recall() >= 0.75, "recall {} {errors:#?}", total.recall());
    assert!(total.precision() >= 0.97, "precision {} {errors:#?}", total.precision());
    assert!(total.accent_recall() >= 0.75);
    assert!(total.p99_us > 0.0);
}

#[test]
fn azerty_layout_is_a_parameter() {
    let e = engine();
    let mut ctx = Context::new("je vais à l'", "ecole");
    ctx.layout = Layout::Azerty;
    assert_eq!(text(&e.decide(&ctx)), Some("école"));
}

// --- cross-language accents ---------------------------------------------------------------

#[test]
fn english_words_become_their_french_accent_twins_only_in_a_french_context() {
    let e = engine();
    assert_eq!(fixed(&e, "je pense que c'est ", "ca"), "ça");
    assert_eq!(fixed(&e, "il est bien ", "tres"), "très");
    assert_eq!(fixed(&e, "il est là quand ", "meme"), "même");
    let d = decide(&e, "je pense que c'est ", "ca");
    assert!(matches!(d, Decision::Replace { kind: Kind::Accent, reason: Reason::AccentCross, .. }), "{d:?}");
    // English or ambiguous context: untouched
    assert_eq!(decide(&e, "I went to the ", "ca"), Decision::Leave);
    assert_eq!(decide(&e, "that is the ", "meme"), Decision::Leave);
    assert_ne!(fixed(&e, "", "tres"), "très", "no context is ambiguous (the sentence capital is fine)");
    assert_eq!(decide(&e, "chat chat ", "tres"), Decision::Leave);
    // a frequent French word is never swapped for its sibling (la / là is an opt-in pair)
    assert_eq!(decide(&e, "je vais à ", "la"), Decision::Leave);
    assert_eq!(decide(&e, "il a ", "a"), Decision::Leave);
}

// --- 2026-12-06: names by their capital, contractions --------------------------------------------

#[test]
fn a_capital_where_no_sentence_starts_is_a_name_at_every_strength() {
    for level in engine::Strength::ALL {
        let data = DataSet::load(bin_dir()).expect("fixtures load");
        let mut e = Engine::new(data, Params::default().with_strength(level));
        e.on_session_start();
        assert_eq!(decide(&e, "I think ", "Thorne"), Decision::Leave, "{level:?}");
        assert_eq!(decide(&e, "we met ", "Mosiac"), Decision::Leave, "{level:?}: a capital mid-sentence is never respelled");
    }
}

#[test]
fn contractions_get_their_apostrophe_in_english_only() {
    let e = engine();
    assert_eq!(fixed(&e, "When I type ", "Im"), "I'm");
    assert_eq!(fixed(&e, "yes ", "im"), "I'm");
    assert_eq!(fixed(&e, "I ", "dont"), "don't");
    assert_eq!(fixed(&e, "", "dont"), "Don't", "a sentence start takes its capital");
    assert_eq!(fixed(&e, "well ", "Thats"), "That's");
    assert_eq!(decide(&e, "I ", "DONT"), Decision::Leave, "all caps stays");
    assert_eq!(decide(&e, "je pense que c'est ", "im"), Decision::Leave, "not in French text");
    let d = decide(&e, "I ", "dont");
    assert!(matches!(d, Decision::Replace { reason: Reason::Contraction, .. }), "{d:?}");
}

#[test]
fn symbol_prefixed_and_suffixed_tokens_and_proper_ive_stay_untouched() {
    let e = engine();
    for tok in ["@teh", "#teh", "/teh", "teh_", "$teh"] {
        assert_eq!(decide(&e, "hello ", tok), Decision::Leave, "{tok} must stay untouched");
    }
    assert_eq!(decide(&e, "Jony ", "Ive"), Decision::Leave);
    assert_eq!(decide(&e, "see ", "(i)"), Decision::Leave);
}

#[test]
fn a_participle_after_its_auxiliary_takes_its_accent() {
    let e = engine();
    assert_eq!(fixed(&e, "il a ", "mange"), "mangé");
    assert_eq!(fixed(&e, "je suis ", "tombe"), "tombé");
    assert_eq!(fixed(&e, "j'ai ", "mange"), "mangé");
    assert_eq!(fixed(&e, "il n'a pas ", "mange"), "mangé");
    let d = decide(&e, "il a ", "mange");
    assert!(matches!(d, Decision::Replace { reason: Reason::Participle, .. }), "{d:?}");
    assert_eq!(decide(&e, "j'ai ", "envie"), Decision::Leave, "a noun far more frequent than its -é form");
    assert_eq!(decide(&e, "il est ", "calme"), Decision::Leave, "after être an adjective is common");
    assert_eq!(decide(&e, "il ", "mange"), Decision::Leave, "no auxiliary: the present tense");
    assert_eq!(decide(&e, "such as ", "resume"), Decision::Leave, "English");
    assert_eq!(decide(&e, "elle est ", "tombée"), Decision::Leave, "typed with its accent: on purpose");
}

#[test]
fn an_english_contraction_after_a_french_sentence_reads_its_own_sentence() {
    let e = engine();
    let mut c = Context::new("je pense que c'est bien. ", "im");
    c.p_fr_prior = Some(0.7);
    assert_eq!(text(&e.decide(&c)), Some("I'm"));
}

#[test]
fn an_infinitive_after_an_auxiliary_is_its_participle_and_back() {
    let e = engine();
    assert_eq!(fixed(&e, "j'ai ", "manger"), "mangé");
    assert_eq!(fixed(&e, "je suis ", "aller"), "allé");
    assert_eq!(decide(&e, "c'est ", "aller"), Decision::Leave, "c'est aller trop loin");
    assert_eq!(decide(&e, "j'ai été ", "manger"), Decision::Leave, "spoken: went to eat");
    assert_eq!(decide(&e, "il est ", "fier"), Decision::Leave, "the adjective, not se fier");
    assert_eq!(fixed(&e, "je veux ", "passé"), "passer");
    let d = decide(&e, "je veux ", "passé");
    assert!(matches!(d, Decision::Replace { reason: Reason::Infinitive, .. }), "{d:?}");
    assert_eq!(decide(&e, "je veux le ", "passé"), Decision::Leave, "le passé: the noun");
    assert_eq!(decide(&e, "je veux aller ", "chez"), Decision::Leave, "chez is no verb form");
}

#[test]
fn chat_words_stretched_letters_and_notation_are_left_as_typed() {
    let e = engine();
    for w in ["thx", "idk", "tbh", "lowkey", "Lol", "yeet"] {
        assert_eq!(decide(&e, "ok so ", w), Decision::Leave, "{w}: chat, typed on purpose");
    }
    assert_eq!(decide(&e, "that was ", "sooo"), Decision::Leave, "stretched for emphasis");
    assert_eq!(decide(&e, "", "Thennnn"), Decision::Leave, "four of a letter: emphasis");
    assert_eq!(decide(&e, "list the ", "one(s)"), Decision::Leave, "a bracket inside: notation");
    assert_eq!(fixed(&e, "I think ", "theyd"), "they'd");
}

#[test]
fn a_possessive_without_its_apostrophe_and_a_lower_case_acronym_one_slip_from_and() {
    let e = engine();
    assert_eq!(fixed(&e, "it is ", "everyones"), "everyone's");
    assert_eq!(fixed(&e, "the ", "childrens"), "children's");
    assert_eq!(fixed(&e, "The staff ", "adn"), "and", "ADN is an acronym; adn after staff is and");
    assert_ne!(fixed(&e, "my ", "amd"), "and", "and never follows my");
}

#[test]
fn a_real_word_one_slip_from_the_word_both_neighbours_want_is_settled_by_the_next_word() {
    let e = engine();
    // (alone, `thee` is a word: left)
    assert_eq!(decide(&e, "I went to ", "thee"), Decision::Leave);
    // with the next word read: `to the quick` is attested on both sides, `thee` on neither
    let mut c = Context::new("I went to ", "thee");
    c.after = "quick fox";
    let d = e.decide(&c);
    assert!(matches!(&d, Decision::Replace { text, reason: Reason::RealWord, .. } if text == "the"), "{d:?}");
    // a word the next word does not settle stays
    let mut c = Context::new("I went to ", "thee");
    c.after = "zzzz fox";
    assert_eq!(e.decide(&c), Decision::Leave);
}

#[test]
fn a_word_already_kept_in_the_text_and_marks_around_a_word_are_the_users() {
    let e = engine();
    assert_eq!(fixed(&e, "a nice ", "mosiac"), "mosaic");
    // typed and kept earlier in this text: meant
    assert_eq!(fixed(&e, "the Mosiac room is nice, and the ", "mosiac"), "mosiac");
    // a mark in front, a comma or a long dash between two words, a hyphen cutting it off
    for typed in ["-mosiac", ",mosiac", "`mosiac", "nice,mosiac", "nice—mosiac", "mosiac-", "mo--siac"] {
        assert_eq!(fixed(&e, "a nice ", typed), typed, "{typed}");
    }
    // wrapping quotes and brackets stay around a fix
    assert_eq!(fixed(&e, "a nice ", "(mosiac"), "(mosaic");
}
