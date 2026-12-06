//! Inflection families: the other forms of the word that was typed (dog / dogs, walk / walks /
//! walked / walking, go / went / gone; petit / petite / petits / petites, mange / manges /
//! mangent, mangé / mangée / manger / mangez). They are what a grammar slip looks like: the right
//! word in the wrong form. The lexicon has no part of speech, so forms are built by rules and
//! kept only when the lexicon knows them (the caller's `fpm` closure); the language model then
//! decides, with the sentence on both sides (`review.rs`). This file only proposes.
//!
//! One table, `FAMILIES`: the irregular English verbs and nouns, the French groups no ending
//! rule gives, and the words that never get a family (`nofam`: function words, and words whose
//! "other form" is another word altogether: his / hi, even / evening, comme / comment).
//! Pure parts (tested): everything. Doc: docs/research/M3b-grammar.md.

use std::collections::{HashMap, HashSet};

use crate::confusion::{Kind, Lang};

/// The table. One entry per line: `kind language words…`; `#` starts a comment.
///
/// - `verb en base past participle`: an irregular verb (its -s and -ing forms follow the rules).
/// - `group en …`: forms of one verb, listed whole (be, have, do).
/// - `num en a b`: inside a group, the pair that differs by number or person (is / are); every
///   other pair of a group differs by tense.
/// - `noun en singular plural`: an irregular plural.
/// - `verbs fr …` / `adjs fr …`: French forms of one word no ending class gives.
/// - `nofam language …`: words that never get, and are never offered as, a family member.
pub const FAMILIES: &str = "
group en be am is are was were been being
group en have has had having
group en do does did done doing
num en is are
num en am is
num en am are
num en was were
num en have has
num en do does

verb en go went gone
verb en say said said
verb en get got gotten
verb en make made made
verb en know knew known
verb en think thought thought
verb en take took taken
verb en see saw seen
verb en come came come
verb en find found found
verb en give gave given
verb en tell told told
verb en feel felt felt
verb en become became become
verb en leave left left
verb en mean meant meant
verb en keep kept kept
verb en begin began begun
verb en show showed shown
verb en hear heard heard
verb en run ran run
verb en bring brought brought
verb en write wrote written
verb en sit sat sat
verb en stand stood stood
verb en lose lost lost
verb en pay paid paid
verb en meet met met
verb en learn learned learnt
verb en lead led led
verb en understand understood understood
verb en speak spoke spoken
verb en grow grew grown
verb en win won won
verb en teach taught taught
verb en buy bought bought
verb en send sent sent
verb en build built built
verb en fall fell fallen
verb en sell sold sold
verb en break broke broken
verb en spend spent spent
verb en drive drove driven
verb en eat ate eaten
verb en catch caught caught
verb en draw drew drawn
verb en choose chose chosen
verb en wear wore worn
verb en fight fought fought
verb en throw threw thrown
verb en sleep slept slept
verb en forget forgot forgotten
verb en sing sang sung
verb en drink drank drunk
verb en swim swam swum
verb en fly flew flown
verb en ride rode ridden
verb en rise rose risen
verb en shake shook shaken
verb en steal stole stolen
verb en wake woke woken
verb en hide hid hidden
verb en bite bit bitten
verb en blow blew blown
verb en hold held held
verb en hang hung hung
verb en lend lent lent
verb en feed fed fed
verb en freeze froze frozen
verb en forgive forgave forgiven
verb en ring rang rung
verb en shoot shot shot
verb en dig dug dug
verb en stick stuck stuck
verb en strike struck struck
verb en swear swore sworn
verb en tear tore torn
verb en bear bore born
verb en lie lay lain
verb en lay laid laid
verb en dream dreamed dreamt
verb en burn burned burnt
verb en deal dealt dealt
verb en sweep swept swept
verb en weep wept wept
verb en bend bent bent
verb en bind bound bound
verb en bleed bled bled
verb en breed bred bred
verb en creep crept crept
verb en flee fled fled
verb en grind ground ground
verb en kneel knelt knelt
verb en light lit lit
verb en seek sought sought
verb en shine shone shone
verb en slide slid slid
verb en spin spun spun
verb en sting stung stung
verb en swing swung swung
verb en wind wound wound
verb en withdraw withdrew withdrawn
verb en overcome overcame overcome
verb en undergo underwent undergone
verb en mistake mistook mistaken
verb en arise arose arisen
verb en awake awoke awoken
verb en beat beat beaten
verb en prove proved proven

noun en man men
noun en woman women
noun en child children
noun en person people
noun en foot feet
noun en tooth teeth
noun en mouse mice
noun en goose geese

# English words that look like a form of another word and are not, and function words
nofam en his this thus its us as yes news always perhaps sometimes less plus across series species
nofam en hi doe ha wa thi new nee fee she morn odd odds
nofam en even evening morning during nothing something anything everything
nofam en one ones the these those there here where when then than that what which who whom whose
nofam en and but for not nor yet with from into onto over under about after before
nofam en will would can could shall should may might must
nofam en her hers herring near nearing right rights well wells still stills back backs
nofam en just most more much very also only such same both each every many some any few own other another
nofam en being                   # (a human being; \"is being\" is rare in typing)

# French: forms no ending class gives
verbs fr est sont es
verbs fr a ont as
verbs fr va vont vas vais
verbs fr fait font fais
verbs fr peut peuvent peux
verbs fr veut veulent veux
verbs fr doit doivent dois
verbs fr sait savent sais
verbs fr vient viennent viens
verbs fr tient tiennent tiens
verbs fr prend prennent prends
verbs fr dit disent dis
verbs fr met mettent mets
verbs fr part partent pars
verbs fr sort sortent sors
verbs fr connaît connaissent connais
verbs fr était étaient étais
verbs fr avait avaient avais
adjs fr tout tous toute toutes
adjs fr long longue longs longues
adjs fr gentil gentille gentils gentilles
adjs fr gros grosse grosses
adjs fr bas basse basses
adjs fr vieux vieille vieilles vieil
adjs fr fou folle fous folles
adjs fr doux douce douces
adjs fr faux fausse fausses
adjs fr frais fraîche fraîches
adjs fr sec sèche secs sèches
adjs fr public publique publics publiques
adjs fr œil yeux
adjs fr travail travaux

# French function words, and words whose other \"form\" is another word
nofam fr le la les un une uns unes de des du ce ces se ses me mes te tes je tu il ils elle elles on nous vous
nofam fr ne pas que qui quoi et ou où à en y si mais donc car ni comme comment dans sur sous pour par avec sans
nofam fr plus très bien mal trop peu puis alors aussi encore jamais toujours souvent gens gent
nofam fr son sa mon ma ton ta notre votre nos vos lui eux moi toi soi
nofam fr dès près après chez vers entre contre depuis pendant quand dont
nofam fr fois foi bois mois trois roi rois toit soit sois voix voie pois poids
nofam fr mai cas case base tant tante temps tempe
";

/// One other form of the typed word.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub to: String,
    pub kind: Kind,
}

/// The parsed table.
#[derive(Clone, Debug, Default)]
pub struct Families {
    /// irregular English verbs: (base, past, participle)
    en_verbs: Vec<[String; 3]>,
    /// base, past or participle -> its verbs
    en_verb_of: HashMap<String, Vec<usize>>,
    en_groups: Vec<Vec<String>>,
    en_group_of: HashMap<String, Vec<usize>>,
    en_num: HashSet<(String, String)>,
    en_nouns: HashMap<String, String>,
    fr_groups: Vec<(Kind, Vec<String>)>,
    fr_group_of: HashMap<String, Vec<usize>>,
    nofam: HashSet<(Lang, String)>,
}

/// The French ending classes: a word that ends in one member may have been meant with another
/// (most are homophones: the slip is in the head). `v`: verb persons (`Kind::Conjugation`),
/// `a`: gender and number (`Kind::Accord`). The first class that gives a form names its kind.
const FR_CLASSES: &[(char, &[&str])] = &[
    ('a', &["é", "ée", "és", "ées"]),
    ('v', &["é", "ée", "és", "ées", "er", "ez"]),
    ('v', &["ais", "ait", "aient"]),
    ('v', &["ois", "oit", "oient"]),
    ('v', &["rai", "rais", "rait", "raient"]),
    ('v', &["ras", "ra"]),
    ('v', &["rons", "ront"]),
    ('a', &["eux", "euse", "euses"]),
    ('a', &["if", "ive", "ifs", "ives"]),
    ('a', &["al", "ale", "aux", "ales"]),
    ('a', &["el", "elle", "els", "elles"]),
    ('a', &["en", "enne", "ens", "ennes"]),
    ('a', &["on", "onne", "ons", "onnes"]),
    ('a', &["et", "ette", "ets", "ettes"]),
    ('a', &["er", "ère", "ers", "ères"]),
    ('a', &["eau", "eaux", "elle", "elles"]),
    ('a', &["eur", "euse", "eurs", "euses"]),
    ('a', &["teur", "trice", "teurs", "trices"]),
    ('a', &["c", "che", "cs", "ches"]),
    ('a', &["", "e", "s", "es"]),
    ('v', &["i", "is", "it"]),
    ('v', &["u", "us", "ut"]),
    ('v', &["uis", "uit"]),
    ('v', &["ins", "int"]),
    ('v', &["ens", "ent"]),
    ('v', &["rs", "rt"]),
    ('v', &["ux", "ut"]),
];

/// The -er verb persons that sound alike: je mange, tu manges, ils mangent (only when the
/// infinitive exists, so `moment` is not `mome` + `ent`).
const FR_ER_PRESENT: [&str; 3] = ["e", "es", "ent"];

/// What French elides before a vowel: j'aime, l'enfant, qu'il.
const FR_ELISIONS: [&str; 13] = ["j", "l", "d", "n", "m", "t", "s", "c", "qu", "jusqu", "lorsqu", "puisqu", "quoiqu"];

impl Families {
    /// Parse a table (unknown lines are skipped).
    pub fn parse(table: &str) -> Families {
        let mut f = Families::default();
        for line in table.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let mut it = line.split_whitespace();
            let (Some(kind), Some(lang)) = (it.next(), it.next()) else { continue };
            let words: Vec<String> = it.map(|w| w.to_string()).collect();
            let lang = match lang {
                "en" => Lang::En,
                "fr" => Lang::Fr,
                _ => continue,
            };
            match (kind, lang) {
                ("verb", Lang::En) if words.len() == 3 => {
                    let i = f.en_verbs.len();
                    for w in &words {
                        let v = f.en_verb_of.entry(w.clone()).or_default();
                        if !v.contains(&i) {
                            v.push(i);
                        }
                    }
                    f.en_verbs.push([words[0].clone(), words[1].clone(), words[2].clone()]);
                }
                ("group", Lang::En) => {
                    let i = f.en_groups.len();
                    for w in &words {
                        f.en_group_of.entry(w.clone()).or_default().push(i);
                    }
                    f.en_groups.push(words);
                }
                ("num", Lang::En) if words.len() == 2 => {
                    f.en_num.insert((words[0].clone(), words[1].clone()));
                    f.en_num.insert((words[1].clone(), words[0].clone()));
                }
                ("noun", Lang::En) if words.len() == 2 => {
                    f.en_nouns.insert(words[0].clone(), words[1].clone());
                    f.en_nouns.insert(words[1].clone(), words[0].clone());
                }
                ("verbs" | "adjs", Lang::Fr) => {
                    let i = f.fr_groups.len();
                    for w in &words {
                        f.fr_group_of.entry(w.clone()).or_default().push(i);
                    }
                    f.fr_groups.push((if kind == "verbs" { Kind::Conjugation } else { Kind::Accord }, words));
                }
                ("nofam", _) => f.nofam.extend(words.into_iter().map(|w| (lang, w))),
                _ => {}
            }
        }
        f
    }

    /// The shipped table.
    pub fn shipped() -> Families {
        Families::parse(FAMILIES)
    }

    fn blocked(&self, lang: Lang, word: &str) -> bool {
        self.nofam.contains(&(lang, word.to_string()))
    }

    /// The bases of the irregular English verbs (the bench draws test verbs from them).
    pub fn irregular_bases(&self) -> impl Iterator<Item = &str> {
        self.en_verbs.iter().map(|v| v[0].as_str())
    }

    /// (base, past, participle) of the irregular verbs `form` belongs to.
    pub fn irregular(&self, form: &str) -> impl Iterator<Item = &[String; 3]> {
        self.en_verb_of.get(form).into_iter().flatten().map(|&i| &self.en_verbs[i])
    }

    /// The other English forms of a lowercase word. `fpm(form)`: the form's English frequency
    /// per million when the lexicon knows it. Forms below `min_fpm` are not offered. Number
    /// partners (dog / dogs, is / are) come first, then the most frequent forms.
    pub fn english(&self, word: &str, fpm: &dyn Fn(&str) -> Option<f32>, min_fpm: f32) -> Vec<Member> {
        if word.is_empty() || self.blocked(Lang::En, word) {
            return Vec::new();
        }
        let norm: String = word.chars().map(|c| if c == '’' { '\'' } else { c }).collect();
        if !norm.chars().all(|c| c.is_ascii_lowercase() || c == '\'') {
            return Vec::new();
        }
        if let Some(pair) = match norm.as_str() {
            "don't" => Some("doesn't"),
            "doesn't" => Some("don't"),
            "isn't" => Some("aren't"),
            "aren't" => Some("isn't"),
            "wasn't" => Some("weren't"),
            "weren't" => Some("wasn't"),
            "hasn't" => Some("haven't"),
            "haven't" => Some("hasn't"),
            _ => None,
        } {
            let mut out = Vec::new();
            if fpm(pair).is_some_and(|f| f >= min_fpm) {
                let to = if word.contains('’') && !word.contains('\'') {
                    pair.replace('\'', "’")
                } else {
                    pair.to_string()
                };
                out.push(Member { to, kind: Kind::Number });
            }
            return out;
        }
        if norm.contains('\'') {
            return Vec::new();
        }
        let mut out: Vec<(Member, f32)> = Vec::new();
        let add = |to: &str, kind: Kind, out: &mut Vec<(Member, f32)>| {
            if to == word || self.blocked(Lang::En, to) || out.iter().any(|(m, _)| m.to == to) {
                return;
            }
            if let Some(f) = fpm(to).filter(|f| *f >= min_fpm) {
                out.push((Member { to: to.to_string(), kind }, f));
            }
        };
        for &g in self.en_group_of.get(word).into_iter().flatten() {
            for f in &self.en_groups[g] {
                let kind = if self.en_num.contains(&(word.to_string(), f.clone())) { Kind::Number } else { Kind::VerbForm };
                add(f, kind, &mut out);
            }
        }
        if let Some(other) = self.en_nouns.get(word) {
            add(other, Kind::Number, &mut out);
        }
        // the lemmas the word may be a form of: itself, and what its ending may hide
        let mut lemmas: Vec<String> = vec![word.to_string()];
        lemmas.extend(un_s(word));
        lemmas.extend(un_ed(word));
        lemmas.extend(un_ing(word));
        lemmas.extend(self.irregular(word).map(|v| v[0].clone()));
        let mut seen: HashSet<String> = HashSet::new();
        for lemma in lemmas {
            if !seen.insert(lemma.clone()) || self.blocked(Lang::En, &lemma) || self.en_group_of.contains_key(&lemma) {
                continue;
            }
            let irregular: Vec<&[String; 3]> = self.irregular(&lemma).filter(|v| v[0] == lemma).collect();
            if irregular.is_empty() && (lemma.len() < 3 || (lemma != word && fpm(&lemma).is_none_or(|f| f < min_fpm))) {
                continue;
            }
            let s = s_forms(&lemma);
            let mut forms: Vec<String> = vec![lemma.clone()];
            forms.extend(s.iter().cloned());
            forms.extend(ing_forms(&lemma));
            if irregular.is_empty() {
                forms.extend(ed_forms(&lemma));
            } else {
                forms.extend(irregular.iter().flat_map(|v| [v[1].clone(), v[2].clone()]));
            }
            if !forms.iter().any(|f| f == word) {
                continue;
            }
            for f in &forms {
                let number = (word == lemma && s.contains(f)) || (*f == lemma && s.iter().any(|x| x == word));
                add(f, if number { Kind::Number } else { Kind::VerbForm }, &mut out);
            }
        }
        rank(out)
    }

    /// The other French forms of a lowercase word (`j'aime` gives `j'aimes`: the elided word in
    /// front is kept). `fpm`: the form's French frequency per million when the lexicon knows it.
    pub fn french(&self, word: &str, fpm: &dyn Fn(&str) -> Option<f32>, min_fpm: f32) -> Vec<Member> {
        let (head, tail) = match word.rfind('\'') {
            Some(at) if FR_ELISIONS.contains(&&word[..at]) => word.split_at(at + 1),
            Some(_) => return Vec::new(),
            None => ("", word),
        };
        if tail.is_empty() || !tail.chars().all(|c| c.is_alphabetic() && c.is_lowercase()) || self.blocked(Lang::Fr, tail) {
            return Vec::new();
        }
        let ok = |f: &str| fpm(f).filter(|x| *x >= min_fpm);
        let mut out: Vec<(Member, f32)> = Vec::new();
        let add = |to: &str, kind: Kind, out: &mut Vec<(Member, f32)>| {
            if to == tail || self.blocked(Lang::Fr, to) || out.iter().any(|(m, _)| m.to[head.len()..] == *to) {
                return;
            }
            if let Some(f) = ok(to) {
                // (number alone is the silent plural mark; anything else of an accord class
                // changes the gender)
                let kind = if kind == Kind::Accord && !number_only(tail, to) { Kind::Gender } else { kind };
                out.push((Member { to: format!("{head}{to}"), kind }, f));
            }
        };
        for &g in self.fr_group_of.get(tail).into_iter().flatten() {
            let (kind, forms) = &self.fr_groups[g];
            for f in forms {
                add(f, *kind, &mut out);
            }
        }
        // je mange / tu manges / ils mangent: only for a verb (its infinitive exists)
        for end in FR_ER_PRESENT {
            if let Some(stem) = tail.strip_suffix(end)
                && stem.chars().count() >= 2
                && fpm(&format!("{stem}er")).is_some()
            {
                for other in FR_ER_PRESENT {
                    add(&format!("{stem}{other}"), Kind::Conjugation, &mut out);
                }
            }
        }
        for (tag, class) in FR_CLASSES {
            let kind = if *tag == 'v' { Kind::Conjugation } else { Kind::Accord };
            for end in class.iter() {
                let Some(stem) = tail.strip_suffix(end) else { continue };
                // (a bare word takes endings from three letters on: "il", "le", "tu" never do; a
                // long ending names its class by itself: b-elle / b-eau)
                if stem.chars().count() < if end.is_empty() { 3 } else if end.len() >= 3 { 1 } else { 2 } {
                    continue;
                }
                for other in class.iter() {
                    add(&format!("{stem}{other}"), kind, &mut out);
                }
            }
        }
        rank(out)
    }
}

/// The two French forms differ by the plural mark only: enfant / enfants, beau / beaux,
/// cheval / chevaux.
fn number_only(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    long.strip_suffix(['s', 'x']) == Some(short) || short.strip_suffix("al").is_some_and(|stem| long.strip_suffix("aux") == Some(stem))
}

/// Number partners first, English -ing forms last (they are the least often meant: the caller
/// keeps the first few), then by frequency.
fn rank(mut out: Vec<(Member, f32)>) -> Vec<Member> {
    let class = |m: &Member| if matches!(m.kind, Kind::Number | Kind::Accord) { 0 } else if m.kind == Kind::VerbForm && m.to.ends_with("ing") { 2 } else { 1 };
    out.sort_by(|a, b| class(&a.0).cmp(&class(&b.0)).then(b.1.total_cmp(&a.1)));
    out.into_iter().map(|(m, _)| m).collect()
}

fn is_vowel(c: u8) -> bool {
    matches!(c, b'a' | b'e' | b'i' | b'o' | b'u')
}

/// The -s form(s) of an English base: dogs, watches, tries, knives, photos.
pub fn s_forms(base: &str) -> Vec<String> {
    let b = base.as_bytes();
    let n = b.len();
    if n < 2 {
        return Vec::new();
    }
    if b[n - 1] == b'y' && !is_vowel(b[n - 2]) {
        return vec![format!("{}ies", &base[..n - 1])];
    }
    if base.ends_with("ch") || base.ends_with("sh") || matches!(b[n - 1], b's' | b'x' | b'z') {
        return vec![format!("{base}es")];
    }
    if b[n - 1] == b'o' {
        return vec![format!("{base}es"), format!("{base}s")];
    }
    if let Some(stem) = base.strip_suffix("fe") {
        return vec![format!("{stem}ves"), format!("{base}s")];
    }
    if b[n - 1] == b'f' && b[n - 2] != b'f' {
        return vec![format!("{}ves", &base[..n - 1]), format!("{base}s")];
    }
    vec![format!("{base}s")]
}

/// The bases an -s form may come from (checked by building the forms back).
fn un_s(word: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(stem) = word.strip_suffix("ies") {
        out.push(format!("{stem}y"));
    }
    if let Some(stem) = word.strip_suffix("ves") {
        out.push(format!("{stem}f"));
        out.push(format!("{stem}fe"));
    }
    if let Some(stem) = word.strip_suffix("es") {
        out.push(stem.to_string());
    }
    if let Some(stem) = word.strip_suffix('s') {
        out.push(stem.to_string());
    }
    out
}

/// The base with its last consonant doubled, when English may double it: stop -> stopp.
fn doubled(base: &str) -> Option<String> {
    let b = base.as_bytes();
    let n = b.len();
    (n >= 3 && !is_vowel(b[n - 1]) && !matches!(b[n - 1], b'w' | b'x' | b'y') && is_vowel(b[n - 2]) && !is_vowel(b[n - 3])).then(|| format!("{base}{}", b[n - 1] as char))
}

/// The regular past form(s): walked, liked, tried, stopped.
pub fn ed_forms(base: &str) -> Vec<String> {
    let b = base.as_bytes();
    let n = b.len();
    if n < 2 {
        return Vec::new();
    }
    if b[n - 1] == b'e' {
        return vec![format!("{base}d")];
    }
    if b[n - 1] == b'y' && !is_vowel(b[n - 2]) {
        return vec![format!("{}ied", &base[..n - 1])];
    }
    let mut out = vec![format!("{base}ed")];
    out.extend(doubled(base).map(|d| format!("{d}ed")));
    out
}

fn un_ed(word: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(stem) = word.strip_suffix("ied") {
        out.push(format!("{stem}y"));
    }
    if let Some(stem) = word.strip_suffix("ed") {
        out.push(stem.to_string());
        out.push(format!("{stem}e"));
        let s = stem.as_bytes();
        if s.len() >= 2 && s[s.len() - 1] == s[s.len() - 2] {
            out.push(stem[..stem.len() - 1].to_string());
        }
    }
    out
}

/// The -ing form(s): walking, making, lying, running, seeing.
pub fn ing_forms(base: &str) -> Vec<String> {
    let n = base.len();
    if n < 2 {
        return Vec::new();
    }
    if let Some(stem) = base.strip_suffix("ie") {
        return vec![format!("{stem}ying")];
    }
    if let Some(stem) = base.strip_suffix('e') {
        return vec![format!("{stem}ing"), format!("{base}ing")];
    }
    let mut out = vec![format!("{base}ing")];
    out.extend(doubled(base).map(|d| format!("{d}ing")));
    out
}

fn un_ing(word: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(stem) = word.strip_suffix("ying") {
        out.push(format!("{stem}ie"));
    }
    if let Some(stem) = word.strip_suffix("ing") {
        out.push(stem.to_string());
        out.push(format!("{stem}e"));
        let s = stem.as_bytes();
        if s.len() >= 2 && s[s.len() - 1] == s[s.len() - 2] {
            out.push(stem[..stem.len() - 1].to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EN: &[&str] = &[
        "dog", "dogs", "walk", "walks", "walked", "walking", "go", "goes", "went", "gone", "going", "is", "are", "was", "were", "be", "been", "am", "have", "has", "had", "having", "write", "writes", "wrote", "written", "writing", "stop", "stops", "stopped", "stopping", "try", "tries", "tried",
        "trying", "make", "makes", "made", "making", "man", "men", "knife", "knives", "his", "hi", "even", "evening", "evens", "verify", "verifies", "verified", "verifying", "finish", "finished", "finishes", "see", "saw", "seen", "sees", "seeing", "bus", "buses", "lie", "lying", "lies", "lay", "lain",
    ];

    fn en(word: &str) -> Vec<(String, Kind)> {
        let fpm = |w: &str| EN.contains(&w).then_some(10.0);
        Families::shipped().english(word, &fpm, 1.0).into_iter().map(|m| (m.to, m.kind)).collect()
    }

    fn tos(v: &[(String, Kind)]) -> Vec<&str> {
        let mut t: Vec<&str> = v.iter().map(|x| x.0.as_str()).collect();
        t.sort_unstable();
        t
    }

    #[test]
    fn english_nouns_and_regular_verbs() {
        assert_eq!(en("dog"), [("dogs".to_string(), Kind::Number)]);
        assert_eq!(en("dogs"), [("dog".to_string(), Kind::Number)]);
        assert_eq!(tos(&en("walk")), ["walked", "walking", "walks"]);
        assert_eq!(en("walk")[0], ("walks".to_string(), Kind::Number));
        assert_eq!(tos(&en("walked")), ["walk", "walking", "walks"]);
        assert!(en("walked").iter().all(|m| m.1 == Kind::VerbForm));
        assert_eq!(tos(&en("stopping")), ["stop", "stopped", "stops"]);
        assert_eq!(tos(&en("tries")), ["tried", "try", "trying"]);
        assert_eq!(tos(&en("making")), ["made", "make", "makes"]);
        assert_eq!(tos(&en("verifies")), ["verified", "verify", "verifying"]);
        assert_eq!(tos(&en("finish")), ["finished", "finishes"]);
        assert_eq!(en("knives"), [("knife".to_string(), Kind::Number)]);
        assert_eq!(en("buses"), [("bus".to_string(), Kind::Number)]);
        assert_eq!(en("man"), [("men".to_string(), Kind::Number)]);
    }

    #[test]
    fn english_irregular_verbs() {
        assert_eq!(tos(&en("went")), ["go", "goes", "going", "gone"]);
        assert_eq!(tos(&en("go")), ["goes", "going", "gone", "went"]);
        assert_eq!(en("go")[0], ("goes".to_string(), Kind::Number));
        assert_eq!(tos(&en("written")), ["write", "writes", "writing", "wrote"]);
        assert_eq!(tos(&en("seen")), ["saw", "see", "seeing", "sees"]);
        assert_eq!(tos(&en("lying")), ["lain", "lay", "lie", "lies"]);
        let is = en("is");
        assert_eq!(tos(&is), ["am", "are", "be", "been", "was", "were"]);
        assert!(is.iter().any(|m| m == &("are".to_string(), Kind::Number)));
        assert!(is.iter().any(|m| m == &("was".to_string(), Kind::VerbForm)));
        assert_eq!(en("has")[0], ("have".to_string(), Kind::Number));
    }

    #[test]
    fn words_that_only_look_like_a_form_stay() {
        assert!(en("his").is_empty());
        assert!(en("hi").is_empty());
        assert!(en("even").is_empty(), "{:?}", en("even"));
        assert!(en("evening").is_empty());
        // not a lowercase ASCII word
        assert!(en("Dog").is_empty());
        assert!(en("don't").is_empty());
    }

    const FR: &[&str] = &[
        "petit", "petite", "petits", "petites", "mange", "manges", "mangent", "manger", "mangé", "mangée", "mangés", "mangées", "mangez", "mangeais", "mangeait", "mangeaient", "enfant", "enfants", "heureux", "heureuse", "heureuses", "cheval", "chevaux", "fini", "finie", "finis", "finit", "finies",
        "aime", "aimes", "aiment", "aimer", "moment", "moments", "tout", "tous", "toute", "toutes", "est", "sont", "es", "beau", "beaux", "belle", "belles", "prend", "prends", "prennent", "peux", "peut", "peuvent", "comme", "comment", "allé", "allée", "allés", "allées", "aller", "allez",
    ];

    fn fr(word: &str) -> Vec<(String, Kind)> {
        let fpm = |w: &str| FR.contains(&w).then_some(10.0);
        Families::shipped().french(word, &fpm, 1.0).into_iter().map(|m| (m.to, m.kind)).collect()
    }

    #[test]
    fn french_gender_and_number() {
        assert_eq!(tos(&fr("petit")), ["petite", "petites", "petits"]);
        assert!(fr("petit").contains(&("petits".to_string(), Kind::Accord)));
        assert!(fr("petit").contains(&("petite".to_string(), Kind::Gender)));
        assert!(fr("petit").contains(&("petites".to_string(), Kind::Gender)));
        assert_eq!(fr("chevaux"), [("cheval".to_string(), Kind::Accord)]);
        assert_eq!(fr("beau")[0].1, Kind::Accord);
        assert_eq!(tos(&fr("petites")), ["petit", "petite", "petits"]);
        assert_eq!(tos(&fr("enfant")), ["enfants"]);
        assert_eq!(tos(&fr("heureuse")), ["heureuses", "heureux"]);
        assert_eq!(tos(&fr("chevaux")), ["cheval"]);
        assert_eq!(tos(&fr("belle")), ["beau", "beaux", "belles"]);
        assert_eq!(tos(&fr("tous")), ["tout", "toute", "toutes"]);
        assert_eq!(tos(&fr("allée")), ["aller", "allez", "allé", "allées", "allés"]);
        assert!(fr("allée").iter().any(|m| m == &("allés".to_string(), Kind::Gender)));
        assert!(fr("allée").iter().any(|m| m == &("allées".to_string(), Kind::Accord)));
        assert!(fr("allée").iter().any(|m| m == &("aller".to_string(), Kind::Conjugation)));
    }

    #[test]
    fn french_verb_persons() {
        assert_eq!(tos(&fr("mange")), ["mangent", "manges"]);
        assert!(fr("mange").iter().all(|m| m.1 == Kind::Conjugation));
        assert_eq!(tos(&fr("mangent")), ["mange", "manges"]);
        assert_eq!(tos(&fr("mangeait")), ["mangeaient", "mangeais"]);
        assert_eq!(tos(&fr("finit")), ["fini", "finis"]);
        assert_eq!(tos(&fr("prend")), ["prends", "prennent"]);
        assert_eq!(tos(&fr("peux")), ["peut", "peuvent"]);
        assert_eq!(tos(&fr("sont")), ["es", "est"]);
        // the elided word in front is kept
        assert_eq!(tos(&fr("j'aime")), ["j'aiment", "j'aimes"]);
        assert_eq!(tos(&fr("l'enfant")), ["l'enfants"]);
    }

    #[test]
    fn french_words_that_only_look_like_a_form_stay() {
        // "moment" is not "mome" + "ent"; "comme" / "comment" are two words
        assert_eq!(tos(&fr("moment")), ["moments"]);
        assert!(fr("comme").is_empty());
        assert!(fr("comment").is_empty());
        assert!(fr("il").is_empty());
        assert!(fr("aujourd'hui").is_empty());
    }

    #[test]
    fn the_frequency_floor_applies() {
        let fpm = |w: &str| match w {
            "dog" => Some(50.0),
            "dogs" => Some(0.2),
            _ => None,
        };
        assert!(Families::shipped().english("dog", &fpm, 1.0).is_empty());
        assert_eq!(Families::shipped().english("dog", &fpm, 0.1).len(), 1);
    }

    #[test]
    fn form_rules() {
        assert_eq!(s_forms("knife"), ["knives", "knifes"]);
        assert_eq!(s_forms("class"), ["classes"]);
        assert_eq!(ed_forms("stop"), ["stoped", "stopped"]);
        assert_eq!(ed_forms("like"), ["liked"]);
        assert_eq!(ed_forms("carry"), ["carried"]);
        assert_eq!(ing_forms("lie"), ["lying"]);
        assert_eq!(ing_forms("see"), ["seing", "seeing"]);
        assert_eq!(ing_forms("run"), ["runing", "running"]);
    }

    #[test]
    fn english_negated_contractions_pair_up() {
        let fpm = |w: &str| match w {
            "don't" | "doesn't" | "isn't" | "aren't" | "wasn't" | "weren't" | "hasn't" | "haven't" => Some(50.0),
            _ => None,
        };
        assert_eq!(Families::shipped().english("doesn't", &fpm, 1.0), vec![Member { to: "don't".into(), kind: Kind::Number }]);
        assert_eq!(Families::shipped().english("wasn’t", &fpm, 1.0), vec![Member { to: "weren’t".into(), kind: Kind::Number }]);
    }
}
