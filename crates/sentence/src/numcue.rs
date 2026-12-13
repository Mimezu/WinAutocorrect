//! Number cues: does the sentence itself say singular or plural, right where a word changes
//! number? The second look's number changes (`Kind::Number`: dog / dogs, is / are, start /
//! starts) are taken only when it does. In real text most words that "sound better" in the
//! other number were right as typed (`the results`, `sales`, `I hope you`); a slip of number
//! nearly always sits next to a word that fixes it: a determiner or a count before a noun
//! (`a mistakes`, `three day`, `many room`), a subject before a verb (`he want`, `they was`,
//! `the towel rack are`).
//! Pure functions, tested below.

/// What the words before say about the change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    /// A cue wants the new form.
    For,
    /// A cue wants the typed form.
    Against,
    /// Nothing says.
    None,
}

/// Before a noun: one thing.
const DET_ONE: &[&str] = &["a", "an", "one", "every", "each", "another", "this", "that", "either", "neither", "single", "per"];
/// Before a noun: several things.
const DET_MANY: &[&str] = &[
    "many", "several", "few", "fewer", "both", "these", "those", "various", "multiple", "numerous", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    "eleven", "twelve", "fifteen", "twenty", "thirty", "forty", "fifty", "hundred", "hundreds", "thousand", "thousands", "million", "millions", "dozen", "dozens", "couple",
];
/// Before a verb: one subject (third person).
const SUBJ_ONE: &[&str] = &["he", "she", "it", "everyone", "everybody", "everything", "someone", "somebody", "something", "nobody", "nothing", "anyone", "anybody", "anything", "noone"];
/// Before a verb: a plural subject (or I / you, which take the plain form).
const SUBJ_MANY: &[&str] = &["we", "they", "you", "these", "those"];

/// Before a verb: a modal or do-support, which takes the plain form (`can verify`, `does work`).
const MODAL: &[&str] = &[
    "can", "could", "will", "would", "should", "must", "might", "may", "shall", "does", "did", "do", "don't", "doesn't", "didn't", "can't", "cannot", "won't", "wouldn't", "couldn't",
    "shouldn't", "mustn't", "let's",
];

/// Plurals without an s, as (one, many): the many side counts as the `-s` side.
const IRREGULAR: &[(&str, &str)] = &[("person", "people"), ("child", "children"), ("man", "men"), ("woman", "women"), ("foot", "feet"), ("tooth", "teeth"), ("mouse", "mice")];

/// The verb pairs whose first member goes with one subject.
const VERB_PAIRS: &[(&str, &str)] = &[("is", "are"), ("was", "were"), ("has", "have"), ("does", "do"), ("doesn't", "don't"), ("isn't", "aren't"), ("wasn't", "weren't"), ("hasn't", "haven't")];

/// Which side of a number pair `w` is on, against `other`: `Some(true)` for the `-s` side
/// (dogs, starts, is, was, has), `Some(false)` for the plain side, `None` when they are no pair.
fn s_side(w: &str, other: &str) -> Option<bool> {
    for &(one, many) in VERB_PAIRS {
        if w == one && other == many {
            return Some(true);
        }
        if w == many && other == one {
            return Some(false);
        }
    }
    for &(one, many) in IRREGULAR {
        if w == many && other == one {
            return Some(true);
        }
        if w == one && other == many {
            return Some(false);
        }
    }
    let is_s_of = |a: &str, b: &str| a.len() > b.len() && a.starts_with(b) && matches!(&a[b.len()..], "s" | "es") || (b.ends_with('y') && a.len() == b.len() + 2 && a.ends_with("ies") && a[..a.len() - 3] == b[..b.len() - 1]);
    if is_s_of(w, other) {
        Some(true)
    } else if is_s_of(other, w) {
        Some(false)
    } else {
        None
    }
}

fn is_verb_pair(a: &str, b: &str) -> bool {
    VERB_PAIRS.iter().any(|&(x, y)| (a == x && b == y) || (a == y && b == x))
}

/// Plurals without an s.
const PLURAL_NO_S: &[&str] = &["people", "children", "men", "women", "police", "feet", "teeth", "mice", "geese", "cattle", "folks"];

/// A word that looks like a plural noun (`chips`, `records`, `people`), not `is`, `this`,
/// `bus`, `glass`.
fn looks_plural(w: &str) -> bool {
    PLURAL_NO_S.contains(&w)
        || w.len() >= 4 && w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is") && !w.ends_with("'s")
}

/// The cue for changing `typed` into `to`, with `before` the lower-case words before it,
/// nearest last (punctuation already split off: an empty slice at a sentence start), and
/// `name_before`: the word before is capitalised mid-sentence (a name: `Fred were`).
pub fn cue(before: &[&str], typed: &str, to: &str, name_before: bool) -> Cue {
    let typed = typed.to_lowercase();
    let to = to.to_lowercase();
    let Some(to_s) = s_side(&to, &typed) else { return Cue::None };
    let verb_pair = is_verb_pair(&typed, &to);
    let p1 = before.last().copied().unwrap_or("");
    let p2 = if before.len() >= 2 { before[before.len() - 2] } else { "" };
    let says = |s_wanted: bool| if s_wanted == to_s { Cue::For } else { Cue::Against };
    // a determiner or a count right before a noun, or one word before (an adjective)
    if !verb_pair {
        for d in [p1, p2] {
            if DET_ONE.contains(&d) {
                return says(false);
            }
            if DET_MANY.contains(&d) || d.chars().all(|c| c.is_ascii_digit()) && !d.is_empty() && d != "1" {
                return says(true);
            }
            if SUBJ_ONE.contains(&d) || SUBJ_MANY.contains(&d) || d == "i" {
                break; // (a pronoun before: no determiner further back counts)
            }
        }
    }
    // a modal right before: the plain verb (never a be/have/do pair: `will is` is no slip of number)
    if MODAL.contains(&p1) && !verb_pair {
        return says(false);
    }
    // (a subject may stand an adverb away: `she always have`, `you really is`)
    let subj = before.iter().rev().take(3).copied().find(|w| !ADVERBS.contains(w)).unwrap_or("");
    let p1 = if verb_pair || SUBJ_ONE.contains(&subj) || SUBJ_MANY.contains(&subj) || subj == "i" { subj } else { p1 };
    // a subject pronoun right before: the word is a verb
    if SUBJ_ONE.contains(&p1) || (verb_pair && matches!(p1, "this" | "one")) {
        return says(true);
    }
    if SUBJ_MANY.contains(&p1) || p1 == "i" {
        // (I was, I has -> have: only the be-forms differ for I)
        if p1 == "i" && matches!(to.as_str(), "was" | "were" | "wasn't" | "weren't") {
            return Cue::None;
        }
        return says(false);
    }
    if !verb_pair {
        // a lot of / lots of / a number of / a couple of: several things
        if p1 == "of" && matches!(p2, "lot" | "lots" | "number" | "couple" | "plenty" | "dozens" | "hundreds" | "thousands" | "millions") {
            return says(true);
        }
        // `a lots of` -> lot: the noun after `a`
        if p1 == "a" || p1 == "an" {
            return says(false);
        }
        return Cue::None;
    }
    // a be/have/do verb: the word before is its subject when it is a noun, or a name
    if name_before {
        return says(true);
    }
    if p1.is_empty() || DET_ONE.contains(&p1) || DET_MANY.contains(&p1) || matches!(p1, "the" | "there" | "here" | "not" | "and" | "or" | "but" | "what" | "who" | "which" | "how" | "why" | "where" | "when" | "that" | "if") {
        return Cue::None;
    }
    if looks_plural(p1) {
        return says(false);
    }
    // (`a clean and redlined version are`: two things joined, no telling)
    let joined = before.iter().rev().take(4).any(|w| matches!(*w, "and" | "or" | "nor"));
    if !joined && p1.len() >= 3 && p1.chars().all(|c| c.is_alphabetic() || c == '\'') && !p1.ends_with("ly") && !p1.ends_with("ed") && !p1.ends_with("ing") {
        return says(true);
    }
    Cue::None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(before: &str, typed: &str, to: &str) -> Cue {
        let words: Vec<&str> = before.split_whitespace().collect();
        cue(&words, typed, to, false)
    }

    #[test]
    fn a_count_or_determiner_before_a_noun_says_its_number() {
        assert_eq!(c("we have", "mistakes", "mistake"), Cue::None);
        assert_eq!(c("what she did was a", "mistakes", "mistake"), Cue::For);
        assert_eq!(c("for three", "day", "days"), Cue::For);
        assert_eq!(c("how many", "room", "rooms"), Cue::For);
        assert_eq!(c("brown the cake on both", "side", "sides"), Cue::For);
        assert_eq!(c("worth every", "pennies", "penny"), Cue::For);
        assert_eq!(c("carved a", "statues", "statue"), Cue::For);
        assert_eq!(c("we have a", "lots", "lot"), Cue::For);
        assert_eq!(c("find a", "buyers", "buyer"), Cue::For);
        assert_eq!(c("two big", "house", "houses"), Cue::For, "an adjective between");
        assert_eq!(c("a lot of", "child", "children"), Cue::For, "a plural without an s");
        assert_eq!(c("a lot of", "earthquake", "earthquakes"), Cue::For);
        assert_eq!(c("the", "results", "result"), Cue::None, "the says nothing");
        assert_eq!(c("these", "dogs", "dog"), Cue::Against);
    }

    #[test]
    fn a_subject_before_a_verb_says_its_number() {
        assert_eq!(c("", "he", "hes"), Cue::None);
        assert_eq!(c("elon musk", "want", "wants"), Cue::None, "a plain verb after a noun: no telling");
        assert_eq!(c("i hope", "you", "yous"), Cue::None);
        assert_eq!(c("so", "he", "he"), Cue::None);
        assert_eq!(c("then he", "want", "wants"), Cue::For);
        assert_eq!(c("they", "was", "were"), Cue::For);
        assert_eq!(c("i", "has", "have"), Cue::For);
        assert_eq!(c("i", "were", "was"), Cue::None);
        assert_eq!(c("the towel rack", "are", "is"), Cue::For);
        assert_eq!(c("these potato chips", "is", "are"), Cue::For);
        assert_eq!(c("vinyl records", "is", "are"), Cue::For);
        assert_eq!(c("the people", "is", "are"), Cue::For);
        assert_eq!(c("", "this", "are"), Cue::None);
        assert_eq!(c("this", "are", "is"), Cue::For);
        assert_eq!(c("no one", "are", "is"), Cue::For);
        assert_eq!(c("she always", "have", "has"), Cue::For);
        assert_eq!(c("you really", "is", "are"), Cue::For);
        assert_eq!(c("how many", "person", "people"), Cue::For);
        assert_eq!(c("a clean and redlined version", "are", "is"), Cue::None);
        assert_eq!(c("the clean version", "are", "is"), Cue::For);
        assert_eq!(cue(&["fred"], "were", "was", true), Cue::For);
        assert_eq!(cue(&["musk"], "want", "wants", true), Cue::None, "a name before a plain word: no telling");
        assert_eq!(c("the", "are", "is"), Cue::None);
        assert_eq!(c("we", "starts", "start"), Cue::For);
        assert_eq!(c("it", "start", "starts"), Cue::For);
        assert_eq!(c("it", "starts", "start"), Cue::Against);
        assert_eq!(c("i will", "verifies", "verify"), Cue::For);
        assert_eq!(c("he doesn't", "wants", "want"), Cue::For);
    }
}

// --- verb forms ----------------------------------------------------------------------------------

/// The shape of a verb form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// walk, perform, give
    Base,
    /// walking
    Ing,
    /// walked (past or participle)
    PastOrParticiple,
    /// went, saw (simple past only)
    Past,
    /// gone, seen, taken
    Participle,
    /// is, are, am (present of be)
    Present,
    Other,
}

/// Forms of be (and their contractions) that take an -ing form or a participle.
const BE: &[&str] = &["am", "is", "are", "was", "were", "be", "been", "being", "i'm", "you're", "we're", "they're", "he's", "she's", "it's", "that's", "there's", "isn't", "aren't", "wasn't", "weren't", "'m", "'re"];
/// Forms of have that take a participle.
const HAVE: &[&str] = &["has", "have", "had", "having", "i've", "you've", "we've", "they've", "hasn't", "haven't", "hadn't", "i'd", "you'd", "he'd", "she'd", "we'd", "they'd"];
/// Words that may stand between an auxiliary and its verb.
const ADVERBS: &[&str] = &["not", "never", "just", "already", "ever", "finally", "always", "also", "still", "really", "even", "only", "now", "all", "both", "actually", "probably", "certainly", "recently", "often"];
/// Words that put a sentence in the past.
const PAST_MARKERS: &[&str] = &["was", "were", "wasn't", "weren't", "had", "hadn't", "did", "didn't", "couldn't", "knew", "told", "said", "saw", "went", "came", "got", "thought", "yesterday", "ago", "last", "earlier", "previously"];

/// The verb cue for changing `typed` into `to` (`Kind::VerbForm`). `form`: what `to` is.
/// `before`: the lower-case words before it, nearest last; `sentence`: every other lower-case
/// word of its sentence.
pub fn verb_cue(before: &[&str], sentence: &[&str], form: Form) -> Cue {
    // the auxiliary: the word before, past an adverb or two
    let mut aux = "";
    for w in before.iter().rev().take(3) {
        if ADVERBS.contains(w) {
            continue;
        }
        aux = w;
        break;
    }
    let modal = MODAL.contains(&aux) || aux == "to";
    let past_text = sentence.iter().any(|w| PAST_MARKERS.contains(w));
    let ok = match form {
        Form::Base => modal,
        Form::Ing => BE.contains(&aux),
        Form::Participle => HAVE.contains(&aux) || BE.contains(&aux),
        Form::PastOrParticiple => HAVE.contains(&aux) || BE.contains(&aux) || (past_text && !modal),
        Form::Past => past_text && !modal && !HAVE.contains(&aux) && !BE.contains(&aux),
        Form::Present => !past_text && sentence.iter().any(|w| matches!(*w, "now" | "currently" | "today" | "nowadays")),
        Form::Other => false,
    };
    if ok { Cue::For } else { Cue::None }
}

#[cfg(test)]
mod verb_tests {
    use super::*;

    fn v(before: &str, rest: &str, form: Form) -> Cue {
        let b: Vec<&str> = before.split_whitespace().collect();
        let mut s = b.clone();
        s.extend(rest.split_whitespace());
        verb_cue(&b, &s, form)
    }

    #[test]
    fn an_auxiliary_or_a_past_word_says_which_form() {
        assert_eq!(v("i've never", "eggs that big", Form::Participle), Cue::For);
        assert_eq!(v("i'm", "from them", Form::Ing), Cue::For);
        assert_eq!(v("janos is finally", "some good food", Form::Ing), Cue::For);
        assert_eq!(v("do you have", "vegetables", Form::PastOrParticiple), Cue::For);
        assert_eq!(v("the dixie chicks will", "just down the street", Form::Base), Cue::For);
        assert_eq!(v("i", "home because it was raining", Form::PastOrParticiple), Cue::For);
        assert_eq!(v("yesterday i", "you", Form::Past), Cue::For);
        // nothing says: no change (`I tamed them` -> tame, `and making it` -> make)
        assert_eq!(v("i", "them in 4 days", Form::Base), Cue::None);
        assert_eq!(v("each step and", "it as painless", Form::Base), Cue::None);
        assert_eq!(v("the", "on our balls last night", Form::Ing), Cue::None);
        assert_eq!(v("power", "where power lies", Form::Present), Cue::None);
    }
}
