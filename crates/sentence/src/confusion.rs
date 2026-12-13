//! The one table of real-word confusions the engine never proposes (both spellings are words, so
//! the engine's "known word: leave it" rule ends the story). Sets (their / there / they're),
//! one-way fixes (dont -> don't), subject-verb agreement (it start -> starts) and the French
//! homophones and -er / -é endings. The table only proposes: the language model decides
//! (`review.rs`). Edit `TABLE` to add a set; nothing else in the crate names a word.
//! Pure parts (tested): the parser, the lookups, the -s rules.

use std::collections::{HashMap, HashSet};

/// Which language a line applies to (decided per word from the engine's running P(French)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lang {
    En,
    Fr,
}

/// What kind of alternative a candidate is (reported per fix, and each kind has its own margin).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// another member of a confusion set: their / there
    Set,
    /// a missing apostrophe: dont -> don't
    Apostrophe,
    /// verb agreement: it start -> starts, they starts -> start
    Agreement,
    /// French past participle against infinitive: j'ai manger -> mangé
    Participle,
    /// a spelling candidate from the engine (the word is not in the dictionaries)
    Spelling,
    /// a frequent word one edit from a rare one: tha -> that
    RareWord,
    /// a known word one slip (or a mix-up by sound) from the word its two neighbours want,
    /// found by the engine (`realword::scan`): you car -> your, less then -> than
    RealWord,
    /// English number or person, the -s: two dog -> dogs, the dogs barks -> bark, is -> are
    Number,
    /// another form of an English verb: yesterday I walk -> walked, has finish -> finished
    VerbForm,
    /// French number, the silent -s / -x: les enfant -> enfants, ils sont content -> contents
    Accord,
    /// French gender (and gender with number): elle est petit -> petite, allé -> allée. Its own
    /// kind: who is spoken of is often not in the sentence, so the model needs to be surer
    Gender,
    /// French verb person: ils mange -> mangent, je fait -> fais, vous manger -> mangez
    Conjugation,
}

impl Kind {
    /// Another form of the typed word (`family.rs`): judged by the family rule of `review.rs`.
    pub fn is_family(self) -> bool {
        matches!(self, Kind::Number | Kind::VerbForm | Kind::Accord | Kind::Gender | Kind::Conjugation)
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Set => "set",
            Kind::Apostrophe => "apostrophe",
            Kind::Agreement => "agreement",
            Kind::Participle => "participle",
            Kind::Spelling => "spelling",
            Kind::RareWord => "rare-word",
            Kind::RealWord => "real-word",
            Kind::Number => "number",
            Kind::VerbForm => "verb-form",
            Kind::Accord => "accord",
            Kind::Gender => "gender",
            Kind::Conjugation => "conjugation",
        }
    }
}

/// The table. One entry per line: `kind language words…`; `#` starts a comment.
///
/// - `set`: every member is an alternative to every other member.
/// - `fix`: one way only, `typed intended` (the typed form is not, or hardly, a word).
/// - `subj3` / `subjn`: subjects that take the -s form / the bare form of the verb that follows.
/// - `agree`: irregular `bare third-person` pairs.
/// - `noagree`: words after a subject that never take or lose an -s (modals, adverbs, pronouns,
///   verbs whose past is their bare form: he put, it cost).
/// - `keep`: `words | previous words`: the word is left alone right after one of those (a verb
///   after its subject: `il a`, `elle est`).
pub const TABLE: &str = "
# English: sets
set en their there they're
set en your you're
set en its it's
set en to too two
set en than then
set en that than
set en lose loose
set en affect effect
set en form from
set en were where
set en of off
set en quiet quite
set en weather whether
set en hear here
set en know no
set en new knew
set en right write
set en whose who's
set en passed past
set en accept except
set en advice advise
set en peace piece
set en want went

# English: missing apostrophes (one way)
fix en im I'm
fix en ive I've
fix en dont don't
fix en cant can't
fix en wont won't
fix en doesnt doesn't
fix en didnt didn't
fix en isnt isn't
fix en wasnt wasn't
fix en arent aren't
fix en couldnt couldn't
fix en wouldnt wouldn't
fix en shouldnt shouldn't
fix en havent haven't
fix en hasnt hasn't
fix en youre you're
fix en theyre they're
fix en thats that's
fix en whats what's
fix en ill I'll

# English: subject-verb agreement
subj3 en he she it
subjn en i you we they
agree en do does
agree en have has
agree en don't doesn't
agree en go goes
noagree en can could will would shall should may might must
noagree en is was has does its this thus us as yes less plus always perhaps sometimes across
noagree en also never just not really still already even only often then now here there
noagree en her him his our their your my me them all both each
noagree en put let cost hurt read cut set hit shut quit spread beat bet burst cast fit split shed

# French: homophones
set fr a à
set fr ou où
set fr ces ses
set fr et est
set fr son sont
set fr on ont
set fr ce se
set fr c'est s'est
set fr la là
set fr mais mes
set fr ça sa
set fr sans s'en
set fr quand quant
set fr ni n'y
set fr si s'y
fix fr cest c'est
fix fr jai j'ai
fix fr quil qu'il
fix fr daccord d'accord
fix fr aujourdhui aujourd'hui
keep fr a est | il elle on qui ce cela ça tout
keep fr ont sont | ils elles qui
";

/// One alternative to a typed word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alt {
    pub to: String,
    pub kind: Kind,
}

/// The parsed table.
#[derive(Clone, Debug, Default)]
pub struct Confusions {
    /// lowercase typed form -> alternatives, per language
    en: HashMap<String, Vec<Alt>>,
    fr: HashMap<String, Vec<Alt>>,
    subj3: HashSet<String>,
    subjn: HashSet<String>,
    /// bare -> third person, and back
    agree_3: HashMap<String, String>,
    agree_n: HashMap<String, String>,
    noagree: HashSet<String>,
    /// (language, word) -> the previous words after which it is left alone
    keep: HashMap<(Lang, String), HashSet<String>>,
}

impl Confusions {
    /// Parse a table (unknown lines are skipped: a typo in the table must not stop the app).
    pub fn parse(table: &str) -> Confusions {
        let mut c = Confusions::default();
        for line in table.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let mut f = line.split_whitespace();
            let (Some(kind), Some(lang)) = (f.next(), f.next()) else { continue };
            let words: Vec<&str> = f.collect();
            let (map, lang) = match lang {
                "en" => (&mut c.en, Lang::En),
                "fr" => (&mut c.fr, Lang::Fr),
                _ => continue,
            };
            match kind {
                "set" => {
                    for a in &words {
                        for b in &words {
                            if a != b {
                                push(map, a, b, Kind::Set);
                            }
                        }
                    }
                }
                "fix" if words.len() == 2 => push(map, words[0], words[1], Kind::Apostrophe),
                "subj3" => c.subj3.extend(words.iter().map(|w| w.to_lowercase())),
                "subjn" => c.subjn.extend(words.iter().map(|w| w.to_lowercase())),
                "agree" if words.len() == 2 => {
                    c.agree_3.insert(words[0].to_string(), words[1].to_string());
                    c.agree_n.insert(words[1].to_string(), words[0].to_string());
                }
                "noagree" => c.noagree.extend(words.iter().map(|w| w.to_string())),
                "keep" => {
                    let mut parts = words.split(|w| *w == "|");
                    let (Some(kept), Some(after)) = (parts.next(), parts.next()) else { continue };
                    for w in kept {
                        c.keep.entry((lang, w.to_string())).or_default().extend(after.iter().map(|a| a.to_string()));
                    }
                }
                _ => {}
            }
        }
        c
    }

    /// The shipped table.
    pub fn shipped() -> Confusions {
        Confusions::parse(TABLE)
    }

    /// The set and apostrophe alternatives of a folded (lowercase, `'`) word.
    pub fn alternatives(&self, folded: &str, lang: Lang) -> &[Alt] {
        let map = match lang {
            Lang::En => &self.en,
            Lang::Fr => &self.fr,
        };
        map.get(folded).map_or(&[], |v| v.as_slice())
    }

    /// The word (folded) is left alone right after `prev` (folded): `il a`, `elle est`.
    pub fn is_kept(&self, folded: &str, prev: &str, lang: Lang) -> bool {
        self.keep.get(&(lang, folded.to_string())).is_some_and(|after| after.contains(prev))
    }

    /// Every typed form the table knows, with its language (the bench injects errors from it).
    pub fn entries(&self, lang: Lang) -> impl Iterator<Item = (&str, &[Alt])> {
        let map = match lang {
            Lang::En => &self.en,
            Lang::Fr => &self.fr,
        };
        map.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    pub fn is_subj3(&self, folded: &str) -> bool {
        self.subj3.contains(folded)
    }

    pub fn is_subjn(&self, folded: &str) -> bool {
        self.subjn.contains(folded)
    }

    /// The agreement alternatives of `word` right after the subject `prev` (both folded): the -s
    /// form after he / she / it, the bare form after I / you / we / they. `is_word` says whether a
    /// form exists in English (the lexicon); only existing forms are proposed.
    pub fn agreement(&self, prev: &str, word: &str, is_word: &dyn Fn(&str) -> bool, out: &mut Vec<String>) {
        if self.is_subj3(prev) {
            if let Some(t) = self.agree_3.get(word) {
                out.push(t.clone());
            } else if self.may_agree(word) && !self.agree_n.contains_key(word) && !word.ends_with('s') {
                out.extend(third_person(word).into_iter().filter(|w| is_word(w)));
            }
        } else if self.is_subjn(prev) {
            if let Some(t) = self.agree_n.get(word) {
                out.push(t.clone());
            } else if self.may_agree(word) && !self.agree_3.contains_key(word) && word.ends_with('s') && !word.ends_with("ss") {
                out.extend(bare_forms(word).into_iter().filter(|w| w.chars().count() >= 3 && is_word(w)));
            }
        }
    }

    fn may_agree(&self, word: &str) -> bool {
        word.chars().count() >= 3 && word.chars().all(|c| c.is_ascii_lowercase()) && !self.noagree.contains(word) && !self.subj3.contains(word) && !self.subjn.contains(word)
    }
}

fn push(map: &mut HashMap<String, Vec<Alt>>, from: &str, to: &str, kind: Kind) {
    let v = map.entry(from.to_lowercase()).or_default();
    if !v.iter().any(|a| a.to == to) {
        v.push(Alt { to: to.to_string(), kind });
    }
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')
}

/// The regular third-person form(s) of a bare verb: start -> starts, watch -> watches, try -> tries.
pub fn third_person(bare: &str) -> Vec<String> {
    let b: Vec<char> = bare.chars().collect();
    let n = b.len();
    if n < 2 {
        return Vec::new();
    }
    if b[n - 1] == 'y' && !is_vowel(b[n - 2]) {
        return vec![format!("{}ies", &bare[..bare.len() - 1])];
    }
    if bare.ends_with("ch") || bare.ends_with("sh") || matches!(b[n - 1], 'x' | 'z' | 'o') {
        return vec![format!("{bare}es")];
    }
    vec![format!("{bare}s")]
}

/// The bare form(s) an -s form may come from: starts -> start, watches -> watch / watche, tries -> try.
pub fn bare_forms(third: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(stem) = third.strip_suffix("ies") {
        out.push(format!("{stem}y"));
    }
    if let Some(stem) = third.strip_suffix("es")
        && (stem.ends_with("ch") || stem.ends_with("sh") || stem.ends_with(['x', 'z', 'o']))
    {
        out.push(stem.to_string());
    }
    if let Some(stem) = third.strip_suffix('s') {
        out.push(stem.to_string());
    }
    out
}

/// The French -er / -é alternative of a lowercase word: manger <-> mangé (the caller checks the
/// form exists).
pub fn participle(word: &str) -> Option<String> {
    if word.chars().count() < 4 {
        return None;
    }
    if let Some(stem) = word.strip_suffix("er") {
        return Some(format!("{stem}é"));
    }
    word.strip_suffix('é').map(|stem| format!("{stem}er"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alts(c: &Confusions, w: &str, lang: Lang) -> Vec<String> {
        c.alternatives(w, lang).iter().map(|a| a.to.clone()).collect()
    }

    #[test]
    fn sets_go_both_ways_and_fixes_one_way() {
        let c = Confusions::shipped();
        assert_eq!(alts(&c, "their", Lang::En), ["there", "they're"]);
        assert_eq!(alts(&c, "they're", Lang::En), ["their", "there"]);
        assert_eq!(alts(&c, "than", Lang::En), ["then", "that"]);
        assert_eq!(alts(&c, "that", Lang::En), ["than"]);
        assert_eq!(alts(&c, "dont", Lang::En), ["don't"]);
        assert!(alts(&c, "don't", Lang::En).is_empty());
        assert_eq!(c.alternatives("im", Lang::En)[0], Alt { to: "I'm".into(), kind: Kind::Apostrophe });
    }

    #[test]
    fn languages_do_not_leak() {
        let c = Confusions::shipped();
        assert_eq!(alts(&c, "a", Lang::Fr), ["à"]);
        assert!(alts(&c, "a", Lang::En).is_empty());
        assert!(alts(&c, "dont", Lang::Fr).is_empty());
        assert_eq!(alts(&c, "ont", Lang::Fr), ["on"]);
    }

    #[test]
    fn agreement_adds_and_removes_the_s() {
        let c = Confusions::shipped();
        let lex = |w: &str| matches!(w, "starts" | "start" | "watches" | "watch" | "tries" | "try" | "wills" | "hers" | "wa");
        let run = |prev: &str, w: &str| {
            let mut v = Vec::new();
            c.agreement(prev, w, &lex, &mut v);
            v
        };
        assert_eq!(run("it", "start"), ["starts"]);
        assert_eq!(run("she", "watch"), ["watches"]);
        assert_eq!(run("he", "try"), ["tries"]);
        assert_eq!(run("they", "starts"), ["start"]);
        assert_eq!(run("we", "tries"), ["try"]);
        assert_eq!(run("it", "do"), ["does"]);
        assert_eq!(run("they", "doesn't"), ["don't"]);
        assert_eq!(run("i", "has"), ["have"]);
        // modals, pronouns and words that are not verbs here stay
        assert!(run("it", "will").is_empty());
        assert!(run("she", "her").is_empty());
        assert!(run("i", "was").is_empty());
        assert!(run("it", "starts").is_empty());
        assert!(run("they", "start").is_empty());
        assert!(run("the", "start").is_empty());
        assert!(run("it", "also").is_empty());
    }

    #[test]
    fn a_verb_after_its_subject_is_kept() {
        let c = Confusions::shipped();
        assert!(c.is_kept("a", "il", Lang::Fr));
        assert!(c.is_kept("est", "elle", Lang::Fr));
        assert!(c.is_kept("sont", "ils", Lang::Fr));
        assert!(!c.is_kept("a", "maison", Lang::Fr));
        assert!(!c.is_kept("à", "il", Lang::Fr));
        assert!(!c.is_kept("a", "il", Lang::En));
        // the past of "put" is "put"
        let mut v = Vec::new();
        c.agreement("he", "put", &|_| true, &mut v);
        assert!(v.is_empty());
    }

    #[test]
    fn s_rules() {
        assert_eq!(third_person("go"), ["goes"]);
        assert_eq!(third_person("play"), ["plays"]);
        assert_eq!(third_person("carry"), ["carries"]);
        assert_eq!(bare_forms("carries"), ["carry", "carrie"]);
        assert_eq!(bare_forms("watches"), ["watch", "watche"]);
        assert_eq!(bare_forms("starts"), ["start"]);
    }

    #[test]
    fn participles() {
        assert_eq!(participle("manger").as_deref(), Some("mangé"));
        assert_eq!(participle("mangé").as_deref(), Some("manger"));
        assert_eq!(participle("mer"), None);
        assert_eq!(participle("table"), None);
    }

    #[test]
    fn a_bad_line_is_skipped() {
        let c = Confusions::parse("set xx a b\nnonsense\nfix en only\nset en lose loose");
        assert_eq!(alts(&c, "lose", Lang::En), ["loose"]);
    }
}
