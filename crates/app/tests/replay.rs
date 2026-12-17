//! Headless replay of the whole keystroke path: a fake hook (the pure `hook_verdict` with the
//! hook's own bookkeeping), the dead-key composer over a US-International table, the
//! `typing::Machine`, the real `Engine` loaded from `data/build/bin`, and a fake injector that
//! applies the machine's actions to a `String` with a caret. Sentences with typos, dead-key
//! accents in both kernel orders, Backspace undo, retype reverts (twice = permanent), keys held
//! during a correction, shortcuts and navigation, Enter as a boundary.
//! Nothing here touches Windows. Skips with a message when the engine data is missing.

use std::path::PathBuf;

use engine::{Engine, FieldKind, Params, RevertOutcome};
use winautocorrect::sim::{Sim, Tap, taps};

fn engine() -> Option<Engine> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("data").join("build").join("bin");
    if !dir.join("lexicon.fst").is_file() {
        eprintln!("replay test skipped: no engine data in {} (run build-data first)", dir.display());
        return None;
    }
    let data = engine::DataSet::load(&dir).expect("engine data");
    let mut e = Engine::new(data, Params::default());
    e.on_session_start();
    Some(e)
}

macro_rules! sim {
    () => {
        match engine() {
            Some(e) => Sim::new(e, FieldKind::Text),
            None => return,
        }
    };
}

#[test]
fn typos_are_fixed_at_the_boundary_and_the_sentence_starts_with_a_capital() {
    let mut s = sim!();
    s.type_str("teh cat sat on teh mat. it was fine, teh end ");
    assert_eq!(s.text(), "The cat sat on the mat. It was fine, the end ");
    assert_eq!(s.corrections.len(), 4, "{:?}", s.corrections);
    assert!(s.corrections.contains(&("teh".into(), "The".into())));
    assert!(s.corrections.contains(&("it".into(), "It".into())));
    // the words left alone were reported with their stats
    assert!(s.typed_outcomes.len() >= 6);
}

#[test]
fn a_boundary_the_hook_did_not_swallow_leaves_the_word() {
    let mut s = sim!();
    s.type_str("teh");
    // the engine fell behind: another key was decoded after the arming letter
    s.hook.last_char_seq += 1;
    s.type_str(" ");
    assert_eq!(s.text(), "teh ");
    assert!(s.corrections.is_empty());
}

#[test]
fn dead_key_accents_type_cleanly_in_both_kernel_orders() {
    let mut s = sim!();
    // l'été as typed on US-International: l ' Space ' e t ' e
    s.run(&[Tap::Key('l'), Tap::Dead('\''), Tap::Key(' '), Tap::Dead('\''), Tap::Key('e'), Tap::Key('t'), Tap::Dead('\''), Tap::Key('e'), Tap::Key(' ')]);
    // (an elision opening the field takes the sentence capital: L'été)
    assert_eq!(s.text(), "L'été ", "the apostrophe and two accents, untouched");
    assert_eq!(s.machine.text(), "L'été ", "the model saw the same text as the app");
    // naïve in a burst (the hook sees the raw keys)
    s.run(&[Tap::Key('n'), Tap::Key('a'), Tap::DeadBurst('"', 'i'), Tap::Key('v'), Tap::Key('e'), Tap::Key(' ')]);
    assert_eq!(s.text(), "L'été naïve ");
    assert_eq!(s.machine.text(), "L'été naïve ");
    // ça va, with the cedilla from the layout's table, then a dead + dead pair
    s.run(&[Tap::Dead('\''), Tap::Key('c'), Tap::Key('a'), Tap::Key(' '), Tap::Key('v'), Tap::Key('a'), Tap::Dead('\''), Tap::Dead('^'), Tap::Key(' ')]);
    assert_eq!(s.text(), "L'été naïve ça va'^ ");
    assert_eq!(s.machine.text(), "L'été naïve ça va'^ ");
    assert!(s.corrections.iter().all(|(t, _)| t != "naïve" && t != "ça" && t != "été"), "{:?}", s.corrections);
}

#[test]
fn french_accents_are_repaired_in_a_french_sentence() {
    let mut s = sim!();
    s.type_str("je vais a l'ecole demain, c'est tres bien ");
    let t = s.text();
    assert!(t.contains("l'école"), "{t}");
    assert!(t.contains("très"), "{t}");
    assert!(t.contains("demain"), "{t}");
}

#[test]
fn backspace_right_after_a_correction_restores_the_word_and_two_reverts_make_it_permanent() {
    let mut s = sim!();
    s.type_str("teh ");
    assert_eq!(s.text(), "The ");
    s.type_str("\u{8}");
    assert_eq!(s.text(), "teh ", "exactly what was typed, space included");
    assert_eq!(s.undos, 1);
    // (counted once the word is kept: when the next word starts)
    assert!(s.reverts.is_empty());
    // the same session: the pair is suppressed, the word stays
    s.type_str("teh ");
    assert_eq!(s.reverts, vec![RevertOutcome::Session]);
    assert_eq!(s.text(), "teh teh ");
    assert_eq!(s.corrections.len(), 1);
    // a new session: corrected again, reverted again and kept: permanent
    s.new_session();
    s.type_str("teh \u{8}x");
    assert_eq!(s.text(), "teh x");
    assert_eq!(s.reverts.last(), Some(&RevertOutcome::Learned("teh".into())));
    s.new_session();
    s.type_str("teh ");
    assert_eq!(s.text(), "teh ", "learned: never corrected again");
    assert!(s.engine.personal().is_user_or_learned_word("teh"));
}

#[test]
fn backspace_later_than_five_seconds_is_a_plain_backspace() {
    let mut s = sim!();
    s.run(&[Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::Key(' '), Tap::Wait(5_000), Tap::Backspace]);
    assert_eq!(s.text(), "The");
    assert_eq!(s.undos, 0);
}

#[test]
fn retyping_the_original_at_the_same_spot_counts_as_a_revert() {
    let mut s = sim!();
    s.type_str("teh x");
    assert_eq!(s.text(), "The x");
    s.type_str("\u{8}\u{8}\u{8}\u{8}\u{8}");
    assert_eq!(s.text(), "");
    s.type_str("teh ");
    assert_eq!(s.text(), "teh ", "the original stays");
    assert_eq!(s.reverts, vec![RevertOutcome::Session]);
    assert_eq!(s.undos, 0);
}

#[test]
fn keys_held_during_a_correction_come_back_in_order_and_disarm_undo() {
    let mut s = sim!();
    s.run(&[Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::During(taps("cat ")), Tap::Key(' ')]);
    assert_eq!(s.text(), "The cat ");
    assert_eq!(s.machine.text(), "The cat ");
    assert_eq!(s.corrections.len(), 1);
    // Backspace now is a plain Backspace: keys came between
    s.type_str("\u{8}");
    assert_eq!(s.text(), "The cat");
    assert_eq!(s.undos, 0);
}

#[test]
fn shortcuts_navigation_and_clicks_reset_the_word() {
    let mut s = sim!();
    s.run(&[Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::Ctrl('a'), Tap::Key(' ')]);
    assert_eq!(s.text(), "teh ");
    s.run(&[Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::Left, Tap::Key(' ')]);
    assert_eq!(s.text(), "teh te h");
    // (after a click the previous word is unknown: a cheap slip into a very common short word
    // is still fixed, but with no sentence capital)
    s.run(&[Tap::Click, Tap::Key('t'), Tap::Key('e'), Tap::Key('h'), Tap::Key(' ')]);
    assert_eq!(s.text(), "teh te hthe ");
    s.type_str("becuase ");
    assert_eq!(s.text(), "teh te hthe because ", "after a click: fixed, but no sentence capital");
    assert_eq!(s.corrections.len(), 2);
}

#[test]
fn enter_is_a_boundary_and_starts_a_new_sentence() {
    let mut s = sim!();
    s.type_str("teh cat\nteh dog ");
    assert_eq!(s.text(), "The cat\nThe dog ");
    assert_eq!(s.corrections.len(), 2);
    // no undo after Enter: the line may be gone (the Backspace just deletes the newline)
    s.type_str("teh\n\u{8}");
    assert_eq!(s.text(), "The cat\nThe dog the");
    assert_eq!(s.corrections.len(), 3);
    assert_eq!(s.undos, 0);
}

#[test]
fn in_a_chat_box_enter_sends_and_the_next_line_starts_fresh() {
    let Some(e) = engine() else { return };
    let mut s = Sim::new(e, FieldKind::Chat);
    s.type_str("teh cat\n");
    assert_eq!(s.text(), "The cat\n");
    s.field.clear();
    s.caret = 0;
    s.type_str("teh dog ");
    assert_eq!(s.text(), "The dog ");
    assert_eq!(s.machine.text(), "The dog ");
}

#[test]
fn names_typed_before_are_never_touched() {
    let mut s = sim!();
    s.type_str("Veyrith ");
    let first = s.text();
    s.new_session();
    s.type_str("hello Veyrith ");
    assert!(s.text().ends_with("Veyrith "), "{} then {}", first, s.text());
    assert!(s.corrections.iter().all(|(t, _)| t != "Veyrith"), "{:?}", s.corrections);
}

#[test]
fn an_undo_followed_by_a_hand_fix_learns_only_the_hand_fix() {
    // the user's case: a typo, a wrong correction, Backspace, then the word written by hand
    let mut s = sim!();
    for _ in 0..3 {
        s.new_session();
        s.type_str("teh ");
        assert_eq!(s.text(), "The ");
        // undo, delete the space and two letters, write "tea"
        s.type_str("\u{8}\u{8}\u{8}\u{8}ea ");
        assert_eq!(s.text(), "Tea ", "the sentence capital is the engine's");
        s.type_str("now ");
    }
    assert!(s.reverts.is_empty(), "never a 'keep as typed'");
    assert!(!s.engine.personal().is_user_or_learned_word("teh"), "the typo is not learned as a word");
    assert!(s.engine.personal().pair_stats("teh", "tea").is_some_and(|p| p.self_corrections > 0.0));
    // "the" was never marked wrong: a new session corrects to a word again
    s.new_session();
    s.type_str("teh ");
    assert_ne!(s.text(), "teh ");
}

#[test]
fn rapid_bilingual_soak_with_elisions_contractions_and_splits() {
    let mut s = sim!();
    s.type_str("im sure teh cat dont want that. ");
    let t1 = s.text();
    assert!(t1.contains("I'm"), "{t1}");
    assert!(t1.contains("the cat"), "{t1}");
    assert!(t1.contains("don't"), "{t1}");
    // French context with elision & accent repair
    s.type_str("je vais a l'ecole demain, c'est tres bien ");
    let t2 = s.text();
    assert!(t2.contains("l'école"), "{t2}");
    assert!(t2.contains("très"), "{t2}");
    assert_eq!(s.text(), s.machine.text());
}

#[test]
fn multi_word_suggestion_and_punctuation_cleanup() {
    let mut s = sim!();
    s.type_str("please ");
    let mut out = vec![];
    let (bs, ins) = s.machine.accept_suggestion("let me", false, &mut out).expect("accept multi-word");
    for _ in 0..bs {
        s.field.pop();
    }
    s.field.extend(ins.chars());
    s.caret = s.field.len();
    assert_eq!(s.text(), "Please let me ");
    s.type_str("know.");
    assert_eq!(s.text(), "Please let me know.");
    assert_eq!(s.machine.text(), "Please let me know.");
}

#[test]
fn long_session_before_cap_preserves_recent_context() {
    let mut s = sim!();
    for _ in 0..45 {
        s.type_str("The cat sat on the mat. ");
    }
    assert!(s.text().len() > 1_050);
    s.type_str("teh ");
    assert!(s.text().ends_with("The "), "expected sentence-start correction after trim: {}", &s.text()[s.text().len().saturating_sub(40)..]);
    assert!(s.text().ends_with(&s.machine.text()));
    assert!(s.machine.text().len() <= 1_024);
    // Immediate Backspace undo still restores "teh " accurately
    s.type_str("\u{8}");
    assert!(s.text().ends_with("teh "), "expected undo after trim: {}", &s.text()[s.text().len().saturating_sub(40)..]);
    assert!(s.text().ends_with(&s.machine.text()));
    assert_eq!(s.undos, 1);
}

/// One line typed in a fresh session (nothing learned from the others).
fn typed(line: &str) -> Option<String> {
    let mut s = Sim::new(engine()?, FieldKind::Text);
    s.type_str(line);
    assert_eq!(s.text(), s.machine.text(), "the model follows the field");
    Some(s.text())
}

#[test]
fn a_space_one_letter_early_or_late_goes_back_to_its_place() {
    for (from, to) in [
        ("Il a mangé un epomme ", "Il a mangé une pomme "),
        ("Il a mangé unep omme.", "Il a mangé une pomme."),
        ("Nou savons mangé ", "Nous avons mangé "),
        ("Je vais dan sla maison ", "Je vais dans la maison "),
        ("She saw th ecat ", "She saw the cat "),
        ("We are i nthe house ", "We are in the house "),
        ("We went tot he store ", "We went to the store "),
        ("It is one o fthe best ", "It is one of the best "),
        ("I want tob e there ", "I want to be there "),
        // (the letter that moves stands by an apostrophe, or is a word by itself)
        ("Tom didn' tknow ", "Tom didn't know "),
        ("Iw as at home ", "I was at home "),
        ("We are so happy that Ic an come ", "We are so happy that I can come "),
        ("Il n'y a pasd 'effet ", "Il n'y a pas d'effet "),
        ("Il veut del 'argent ", "Il veut de l'argent "),
        // (neither typed word exists)
        ("They sell golde noats ", "They sell golden oats "),
        ("Ils onte ncore faim ", "Ils ont encore faim "),
        // (a space, not a missing accent)
        ("Il est allé a uclub ", "Il est allé au club "),
    ] {
        let Some(got) = typed(from) else { return };
        assert_eq!(got, to, "{from}");
    }
}

#[test]
fn an_ordinary_typo_is_not_taken_for_a_moved_space() {
    // (each could be read as a moved space: "of rit", "year mold", "he sat", "when tout")
    for (line, never) in [("nothing to show ofr it ", "rit"), ("a 2 yearm old dog ", "mold"), ("But hes at a different stage ", "sat"), ("I whent out and told them ", "tout"), ("The only thing I have abou this ", "his "), ("Tu as bu ta bière ", "but"), ("Tom a bu ta bière ", "but"), ("How do you feel abou this ", "his "), ("Je sais que Tom eet Marie ", "To "), ("The Cossacks' sun ", "un ")] {
        let Some(got) = typed(line) else { return };
        assert!(!got.contains(&format!(" {never}")), "{line} -> {got}");
    }
}

#[test]
fn a_and_a_grave_are_told_apart_in_french() {
    for (from, to) in [
        ("C'est a voir ", "C'est à voir "),
        ("Il à mangé une pomme ", "Il a mangé une pomme "),
        ("Je pense a toi ", "Je pense à toi "),
        ("Elle à une voiture ", "Elle a une voiture "),
        ("J'ai mal a la tête ", "J'ai mal à la tête "),
        ("Il commence a pleuvoir.", "Il commence à pleuvoir."),
        ("Je raconte tout a Tom ", "Je raconte tout à Tom "),
        ("Elle ressemble a sa mère ", "Elle ressemble à sa mère "),
        ("Personne ne les à appelés ", "Personne ne les a appelés "),
        ("La police à trouvé ", "La police a trouvé "),
        ("C'était il y à quelques semaines ", "C'était il y a quelques semaines "),
    ] {
        let Some(got) = typed(from) else { return };
        assert_eq!(got, to, "{from}");
    }
    for line in ["Il a faim ", "Quel âge a ton frère ", "Il y a un chat ", "Ce que tu fais a du sens ", "La Chine a Taïwan ", "Elle aussi a ses raisons ", "L'un de nous deux a tort ", "Combien de voitures a Alex ", "Il entra à pas lents ", "La lumière a une couleur ", "Arrives-tu à le faire ", "She has a double room ", "We had a message ", "It is a pleasure ", "He led a double life ", "Il nous a dit ", "Elle pense à lui ", "Il reste à la maison "] {
        let Some(got) = typed(line) else { return };
        assert_eq!(got, line);
    }
}

#[test]
fn one_backspace_undoes_both_words_and_the_pair_then_stays() {
    let mut s = sim!();
    s.type_str("Il mange un epomme ");
    assert_eq!(s.text(), "Il mange une pomme ");
    s.type_str("\u{8}");
    assert_eq!(s.text(), "Il mange un epomme ", "both words as typed");
    s.type_str("verte. Il mange un epomme ");
    assert!(s.text().ends_with("un epomme "), "undone once: left alone for the session: {}", s.text());
    // neither half became a word of the user's
    assert!(!s.engine.personal().is_user_or_learned_word("epomme"));
    assert!(!s.engine.personal().in_session_lexicon("un epomme"));
}

#[test]
fn the_halves_of_a_repeated_slip_are_not_learned_as_words() {
    let mut s = sim!();
    for _ in 0..8 {
        s.type_str("We saw th ecat again. ");
    }
    assert_eq!(s.text().matches("We saw the cat again.").count(), 8, "{}", s.text());
    assert!(!s.engine.personal().is_user_or_learned_word("th"));
}

#[test]
fn the_same_pair_typed_again_at_the_same_spot_stays() {
    let mut s = sim!();
    s.type_str("Il mange un epomme ");
    s.type_str(&"\u{8}".repeat("un epomme ".len() + 1));
    let base = s.text();
    s.type_str(" un epomme ");
    assert!(base.starts_with("Il mange"), "{base}");
    assert!(s.text().ends_with("un epomme "), "{}", s.text());
}

#[test]
fn a_missing_letter_is_not_a_missing_accent() {
    // (la porte, au lit, sa santé: `à` would be a second mistake)
    for line in ["Tu peux fermer a porte ", "Il est l'heure d'aller a lit ", "Elle s'inquiète pour a santé "] {
        let Some(got) = typed(line) else { return };
        assert!(!got.contains('à'), "{line} -> {got}");
    }
}

#[test]
fn ca_gets_its_cedilla_in_french() {
    for (from, to) in [
        ("il m’a dit ca ce matin, c’est top!", "Il m’a dit ça ce matin, c’est top!"),
        ("Et oui carrément essayons de faire ca !", "Et oui carrément essayons de faire ça !"),
        ("C'est ca ", "C'est ça "),
        ("comme ca ", "Comme ça "),
        ("on a fait ca ", "On a fait ça "),
        ("ca va bien ", "Ça va bien "),
        ("ca m'a fait rire ", "Ça m'a fait rire "),
        ("Arrêtez ca!", "Arrêtez ça!"),
        ("C'est ca. 2024 était bien ", "C'est ça. 2024 était bien "),
        ("ca 1900 ", "Ca 1900 "),
        ("Tom a demandé ca.", "Tom a demandé ça."),
        ("ca\n", "Ça\n"),
        ("ca?", "Ça?"),
        ("Tom, ca va ", "Tom, ça va "),
        ("San Francisco, ca te dit ", "San Francisco, ça te dit "),
        ("Je vais faire ca 2 fois ", "Je vais faire ça 2 fois "),
    ] {
        let Some(got) = typed(from) else { return };
        assert_eq!(got, to, "{from}");
    }
    // (English, a word French has too, a name, two ways to take the accents)
    for line in ["It was built ca 1900 ", "It was built ca. 1900 ", "Cette église a été construite ca 1850 et ", "Un vase ca 1890-1910 ", "Un vase ca. 1850 ", "Vase ca. 1850 ", "Cette église a été construite ca. 1850 et ", "We moved to ca last year ", "San Diego, ca 92101 ", "J'habite à San Diego, ca ", "He lives in Palo Alto, ca.", "The ca certificate expired ", "Ca certificate expired ", "Tu me tues avec tes blagues ", "I like frederic chopin "] {
        let Some(got) = typed(line) else { return };
        assert_eq!(got, line);
    }
    let Some(got) = typed("Il depose une plainte ") else { return };
    assert!(!got.contains("déposé"), "{got}");
}
