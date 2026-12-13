//! French past participles typed without their accent after an auxiliary: `il a mange` ->
//! `mangé`, `je suis tombe` -> `tombé`, `on a reserve` -> `réservé`. The typed form is often a
//! word of its own (il mange, une tombe), so the accent pass never looks at it: what decides is
//! the word before. After a form of avoir the participle is the rule (`j'ai envie`, `il a faim`
//! aside: those nouns are far more frequent than any `-é` form of theirs); after être an
//! adjective is common (`il est calme`, `c'est vide`), so the `-é` form must be frequent too.
//! A bare `a` counts only after a subject (`il a`, `Paris a`): alone it is often `à` typed
//! without its accent (`a cause de`). Up to two adverbs may sit between (`n'a pas`, `a déjà`).
//! Pure parts (tested): `auxiliary`, `participle_shape`. Doc: docs/ENGINE.md §2.

/// The auxiliary found before the word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aux {
    Avoir,
    Etre,
}

const AVOIR: &[&str] = &[
    "ai", "as", "avons", "avez", "ont", "avais", "avait", "avions", "aviez", "avaient", "aurai", "auras", "aura", "aurons", "aurez", "auront", "aurais", "aurait", "aurions", "auriez", "auraient", "avoir", "ayant", "eu", "aie", "aies", "ait", "ayons", "ayez", "aient",
];

const ETRE: &[&str] = &[
    "suis", "es", "est", "sommes", "êtes", "etes", "sont", "étais", "etais", "était", "etait", "étions", "etions", "étiez", "etiez", "étaient", "etaient", "serai", "seras", "sera", "serons", "serez", "seront", "serais", "serait", "serions", "seriez", "seraient", "être", "etre", "été", "ete", "sois", "soit", "soyons", "soyez", "soient", "fus", "fut", "furent",
];

/// Words that may sit between the auxiliary and the participle.
const BETWEEN: &[&str] = &[
    "pas", "plus", "jamais", "rien", "déjà", "deja", "bien", "tout", "toujours", "encore", "vraiment", "trop", "beaucoup", "souvent", "enfin", "aussi", "même", "meme", "juste", "presque", "finalement", "mal", "vite", "ensuite", "point", "guère", "guere", "sûrement", "surement", "probablement", "certainement", "peut-être", "peut-etre", "tous", "toutes", "très", "tres", "pourtant", "longtemps", "longuement", "seulement", "tellement", "bientôt", "bientot", "parfois", "rarement", "complètement", "completement", "totalement", "mieux", "moins", "assez", "ainsi", "si",
];

/// Subjects after which a bare `a` is the verb (otherwise it may be `à` without its accent).
const SUBJECTS: &[&str] = &["il", "elle", "on", "qui", "ça", "ca", "cela", "ceci", "tout", "rien", "personne", "chacun", "quelqu'un", "quelqu’un", "lui", "y"];

/// The elision of a token (`j'ai` -> `ai`, `s'est` -> `est`, `n'a` -> `a`, elided = true).
fn unelide(t: &str) -> (&str, bool) {
    for ap in ['\'', '’'] {
        if let Some(i) = t.find(ap)
            && i <= 2
        {
            return (&t[i + ap.len_utf8()..], true);
        }
    }
    (t, false)
}

/// The auxiliary right before the word (`before` ends with a space), across at most two
/// adverbs, within the sentence.
pub fn auxiliary(before: &str) -> Option<Aux> {
    find(before).map(|f| f.aux)
}

/// French-only subject pronouns: one right before the auxiliary (`il a`, `tu as`, `j'ai`)
/// says the sentence is French even when it is too short for the language estimate.
const PRONOUNS: &[&str] = &["je", "j", "tu", "il", "elle", "on", "nous", "vous", "ils", "elles"];

/// The auxiliary follows a French subject pronoun (`il a`, `tu as`, `j'ai`, `il n'a pas`).
pub fn after_pronoun(before: &str) -> bool {
    find(before).is_some_and(|f| f.pronoun)
}

/// What `find` saw before the word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub aux: Aux,
    /// The subject is a French pronoun (`il a`, `j'ai`, `as-tu`).
    pub pronoun: bool,
    /// The subject is `ce` (`c'est`, `ce n'est pas`): `c'est aller trop loin` is right.
    pub ce: bool,
    /// The auxiliary is `été` (`j'ai été manger` is spoken French for `je suis allé manger`).
    pub ete: bool,
}

/// An inverted auxiliary (`as-tu`, `a-t-il`, `est-elle`): the verb, and whether a pronoun
/// followed it.
fn uninvert(w: &str) -> (&str, bool) {
    if let Some(i) = w.find('-') {
        let rest = w[i + 1..].trim_start_matches("t-");
        if PRONOUNS.contains(&rest) || rest == "ce" {
            return (&w[..i], PRONOUNS.contains(&rest));
        }
    }
    (w, false)
}

pub fn find(before: &str) -> Option<Found> {
    if !before.ends_with(' ') {
        return None;
    }
    let mut toks: Vec<&str> = Vec::with_capacity(4);
    for raw in before.split_whitespace().rev().take(5) {
        toks.push(raw);
    }
    let bare = |s: &str| s.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let mut i = 0;
    while i < toks.len() {
        let raw = toks[i];
        if raw.ends_with(['.', '!', '?', ':', ';', '…', ',']) {
            return None;
        }
        let lower = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’' && c != '-').to_lowercase();
        let (word, elided) = unelide(&lower);
        let (word, inverted) = uninvert(word);
        let first = lower.split(['\'', '’']).next().unwrap_or("");
        // The subject: a pronoun elided onto the auxiliary (`j'ai`), else the token before it
        // (`il a`, `il n'a`, `ce n'est`), or after it (`as-tu`).
        let prev = || toks.get(i + 1).map(|s| bare(s)).unwrap_or_default();
        let pronoun = || inverted || (elided && PRONOUNS.contains(&first)) || PRONOUNS.contains(&prev().as_str());
        let ce = || (elided && first == "c") || prev() == "ce" || prev() == "c" || lower.ends_with("-ce");
        let found = |aux| Found { aux, pronoun: pronoun(), ce: ce(), ete: word == "été" || word == "ete" };
        if ETRE.contains(&word) {
            return Some(found(Aux::Etre));
        }
        if AVOIR.contains(&word) {
            return Some(found(Aux::Avoir));
        }
        if word == "a" {
            if elided || inverted {
                return Some(found(Aux::Avoir));
            }
            let subject = toks.get(i + 1).map(|s| s.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’'));
            return subject.filter(|s| SUBJECTS.contains(&s.to_lowercase().as_str()) || (s.chars().next().is_some_and(|c| c.is_uppercase()) && s.chars().count() > 1)).map(|_| found(Aux::Avoir));
        }
        if i < 2 && BETWEEN.contains(&word) {
            i += 1;
            continue;
        }
        return None;
    }
    None
}

/// Verbs whose next verb is an infinitive (`je veux manger`, `il faut partir`, `tu devais
/// appeler`, `je vais voir`, `sais-tu nager`).
const TAKE_INFINITIVE: &[&str] = &[
    "peux", "peut", "pouvons", "pouvez", "peuvent", "pouvais", "pouvait", "pouvions", "pouviez", "pouvaient", "pourrai", "pourras", "pourra", "pourrons", "pourrez", "pourront", "pourrais", "pourrait", "pourrions", "pourriez", "pourraient", "pouvoir", "puisse", "puisses", "puissent",
    "veux", "veut", "voulons", "voulez", "veulent", "voulais", "voulait", "voulions", "vouliez", "voulaient", "voudrai", "voudras", "voudra", "voudrons", "voudrez", "voudront", "voudrais", "voudrait", "voudrions", "voudriez", "voudraient", "vouloir", "veuille", "veuillez",
    "dois", "doit", "devons", "devez", "doivent", "devais", "devait", "devions", "deviez", "devaient", "devrai", "devras", "devra", "devrons", "devrez", "devront", "devrais", "devrait", "devrions", "devriez", "devraient", "devoir",
    "faut", "fallait", "faudra", "faudrait",
    "vais", "vas", "va", "allons", "allez", "vont", "allais", "allait", "allions", "alliez", "allaient", "aller", "irai", "iras", "ira", "irons", "irez", "iront", "irais", "irait",
    "sais", "sait", "savons", "savez", "savent", "savais", "savait", "savoir", "saurai", "saura", "saurais", "saurait",
    "ose", "oses", "osons", "osez", "osent", "osais", "osait", "oser",
];

/// Causative faire (`il s'est fait piquer`, `fais voir`): after an article it is the noun
/// (`un fait isolé`), after `est` the participle (`c'est fait main`).
const FAIRE: &[&str] = &["fais", "fait", "faisons", "faites", "font", "faisais", "faisait", "faisaient", "faire", "ferai", "feras", "fera", "ferons", "ferez", "feront", "ferais", "ferait"];

/// Object pronouns that sit between the verb and its infinitive (`je veux te voir`). `le`,
/// `la`, `les` are left out: they are articles as often (`je veux le résumé`).
const CLITICS: &[&str] = &["me", "te", "se", "nous", "vous", "lui", "leur", "y", "en", "ne"];

const ARTICLES: &[&str] = &["un", "une", "le", "la", "les", "l", "ce", "cet", "du", "au", "aux", "des", "de", "d", "mon", "ton", "son", "notre", "votre", "leur", "en"];

/// What asks for an infinitive right before the word: a verb (`je veux`, `il s'est fait`;
/// French on its own) or `pour` / `sans` (`true` = a verb).
pub fn infinitive_slot(before: &str) -> Option<bool> {
    if !before.ends_with(' ') {
        return None;
    }
    let toks: Vec<&str> = before.split_whitespace().rev().take(6).collect();
    let bare = |s: &str| s.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’' && c != '-').to_lowercase();
    let mut skipped = 0;
    for (i, raw) in toks.iter().enumerate() {
        if raw.ends_with(['.', '!', '?', ':', ';', '…', ',']) {
            return None;
        }
        let lower = bare(raw);
        let (word, _) = unelide(&lower);
        let (word, _) = uninvert(word);
        if TAKE_INFINITIVE.contains(&word) {
            return Some(true);
        }
        if FAIRE.contains(&word) {
            let prev = toks.get(i + 1).map(|s| bare(s)).unwrap_or_default();
            let (prev_word, prev_elided) = unelide(&prev);
            let reflexive = prev_elided && prev.starts_with('s');
            let noun_or_done = ARTICLES.contains(&prev.as_str()) || prev == "tout" || (["est", "était", "etait", "sont", "été", "ete"].contains(&prev_word) && !reflexive);
            return (!noun_or_done).then_some(true);
        }
        if i == 0 && (word == "pour" || word == "sans") {
            return Some(false);
        }
        if skipped < 3 && (CLITICS.contains(&word) || BETWEEN.contains(&word)) {
            skipped += 1;
            continue;
        }
        return None;
    }
    None
}

/// The typed word could be a participle missing its final accent: it ends in `e`, `es`, `ee`
/// or `ees` (`mange`, `tombes`, `tombee`) and `candidate` is the same with `é` there.
pub fn participle_shape(typed: &str, candidate: &str) -> bool {
    let ends = |w: &str, plain: &str, acc: &str| typed.ends_with(plain) && w.ends_with(acc) && typed.chars().count() == w.chars().count();
    candidate.chars().count() >= 4 && (ends(candidate, "ees", "ées") || ends(candidate, "ee", "ée") || ends(candidate, "es", "és") || ends(candidate, "e", "é"))
}

/// After avoir the `-é` form needs this share of the typed word's frequency (`j'ai envie`:
/// `envié` is far rarer); after être, a larger one (`il est calme`, `c'est vide`).
pub fn min_ratio(aux: Aux) -> f32 {
    match aux {
        Aux::Avoir => 0.02,
        Aux::Etre => 0.25,
    }
}

/// For the infinitive typed after an auxiliary (`j'ai manger`), the `-é` form needs this share
/// of its frequency: none of a verb, but `il est fier` (`fié`, se fier) must stay.
pub fn verb_ratio(aux: Aux) -> f32 {
    match aux {
        Aux::Avoir => 0.01,
        Aux::Etre => 0.03,
    }
}

/// After a verb that takes an infinitive, the `-er` form needs this share of the typed `-é`.
pub const INFINITIVE_RATIO: f32 = 0.02;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_auxiliary_is_found_across_adverbs_and_elisions() {
        assert_eq!(auxiliary("il a "), Some(Aux::Avoir));
        assert_eq!(auxiliary("j'ai "), Some(Aux::Avoir));
        assert_eq!(auxiliary("je n'ai pas "), Some(Aux::Avoir));
        assert_eq!(auxiliary("il a déjà "), Some(Aux::Avoir));
        assert_eq!(auxiliary("Paris a "), Some(Aux::Avoir));
        assert_eq!(auxiliary("je suis "), Some(Aux::Etre));
        assert_eq!(auxiliary("il s'est "), Some(Aux::Etre));
        assert_eq!(auxiliary("elles sont toutes "), Some(Aux::Etre));
        // a bare `a` with no subject may be à; a sentence end breaks it
        assert_eq!(auxiliary("a "), None);
        assert_eq!(auxiliary("merci a "), None);
        assert_eq!(auxiliary("il a. "), None);
        assert_eq!(auxiliary("il a une "), None);
        assert_eq!(auxiliary("il mange "), None);
        assert_eq!(auxiliary("il a"), None);
    }

    #[test]
    fn the_subject_and_inversions_are_seen() {
        let f = find("Lui as-tu ").unwrap();
        assert_eq!((f.aux, f.pronoun), (Aux::Avoir, true));
        assert!(find("a-t-il ").is_some_and(|f| f.pronoun));
        assert!(find("c'est ").is_some_and(|f| f.ce && f.aux == Aux::Etre));
        assert!(find("ce n'est pas ").is_some_and(|f| f.ce));
        assert!(find("j'ai été ").is_some_and(|f| f.ete));
        assert!(find("je te l'ai pourtant ").is_some_and(|f| f.pronoun || f.aux == Aux::Avoir));
        assert!(!find("il est ").unwrap().ce);
    }

    #[test]
    fn an_infinitive_is_asked_for_after_modals_causative_faire_pour_and_sans() {
        assert_eq!(infinitive_slot("je veux "), Some(true));
        assert_eq!(infinitive_slot("tu devais "), Some(true));
        assert_eq!(infinitive_slot("vous devez vous "), Some(true));
        assert_eq!(infinitive_slot("je ne veux pas "), Some(true));
        assert_eq!(infinitive_slot("peux-tu "), Some(true));
        assert_eq!(infinitive_slot("elle s'est fait "), Some(true));
        assert_eq!(infinitive_slot("tu as fait "), Some(true));
        assert_eq!(infinitive_slot("pour "), Some(false));
        // the noun, the done thing, an article, a sentence end
        assert_eq!(infinitive_slot("un fait "), None);
        assert_eq!(infinitive_slot("c'est fait "), None);
        assert_eq!(infinitive_slot("en fait "), None);
        assert_eq!(infinitive_slot("je veux le "), None);
        assert_eq!(infinitive_slot("je veux. "), None);
        assert_eq!(infinitive_slot("il semble "), None);
    }

    #[test]
    fn only_the_final_e_takes_the_accent() {
        assert!(participle_shape("mange", "mangé"));
        assert!(participle_shape("tombee", "tombée"));
        assert!(participle_shape("tombes", "tombés"));
        assert!(participle_shape("reserve", "réservé"));
        assert!(!participle_shape("reserve", "réserve"));
        assert!(!participle_shape("mange", "mangée"));
        assert!(!participle_shape("ete", "été"), "too short to be sure");
    }
}
