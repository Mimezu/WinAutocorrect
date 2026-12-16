//! The personal model (02 §3): the user's own lists (`word`, `Word!`, `typed => intended`),
//! words learned from reverts and from confident use, pair statistics with decay, the session
//! lexicon, per-app lexicons and topic groups. One revert suppresses a correction for the
//! session; two make the typed word permanent. A password-like token is never learned.
//! The app drives it through `on_session_start`, `on_correction`, `on_revert`, `on_word_typed`.
//! Pure parts (tested): the list format both ways, every revert rule, promotion, decay, groups.
//! Doc: docs/ENGINE.md §6.

use std::collections::{HashMap, HashSet};

use crate::params::Params;
use crate::token::{Casing, casing, lower};

/// Where a learned word came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Source {
    /// typed by hand in the lists
    Manual,
    /// imported from a file (names list)
    Imported,
    /// reverted twice: "keep as typed"
    Reverted,
    /// typed confidently three times across two sessions
    ConfidentUse,
}

impl Source {
    fn tag(self) -> &'static str {
        match self {
            Source::Manual => "manual",
            Source::Imported => "imported",
            Source::Reverted => "reverted",
            Source::ConfidentUse => "confident",
        }
    }
    fn parse(s: &str) -> Option<Source> {
        Some(match s {
            "manual" => Source::Manual,
            "imported" => Source::Imported,
            "reverted" => Source::Reverted,
            "confident" => Source::ConfidentUse,
            _ => return None,
        })
    }
}

/// A word the engine knows because of the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Learned {
    /// The word with the casing the user types.
    pub word: String,
    /// Always rewrite the word in this casing.
    pub forced_casing: bool,
    pub source: Source,
    pub count: u32,
    pub first_seen: u64,
    pub last_seen: u64,
    /// Import group (file name), for removal as a group.
    pub group: Option<String>,
}

/// Statistics of one (typed -> intended) pair.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PairStats {
    /// Decayed count of accepted corrections.
    pub accepts: f32,
    pub accepts_at: u64,
    /// Reverts never decay.
    pub reverts: u32,
    /// Decayed count of the user fixing this typo this way themselves.
    pub self_corrections: f32,
    pub self_corrections_at: u64,
}

/// Sightings of an unknown word across sessions (for confident-use promotion).
#[derive(Clone, Debug, Default, PartialEq)]
struct Sightings {
    confident: u32,
    sessions: u32,
    last_session: u32,
    this_session: u32,
    /// casing -> count
    casings: Vec<(String, u32)>,
}

/// What `on_revert` did.
#[derive(Clone, Debug, PartialEq)]
pub enum RevertOutcome {
    /// Suppressed for this session only.
    Session,
    /// The pair is now permanent "keep as typed"; the word was learned.
    Learned(String),
    /// A casing revert: the casing preference was stored at once.
    Casing(String),
}

/// What `on_word_typed` did.
#[derive(Clone, Debug, PartialEq)]
pub enum TypedOutcome {
    Nothing,
    /// Promoted to the personal lexicon (with forced casing if the casing is consistent).
    Learned { word: String, forced_casing: bool },
    /// Joined an app lexicon.
    AppWord(String),
}

#[derive(Default)]
pub struct Personal {
    /// user list: lowercase -> (word, forced casing)
    user_words: HashMap<String, (String, bool)>,
    /// user rules: lowercase typed -> intended
    rules: HashMap<String, String>,
    /// learned words: lowercase -> entry
    learned: HashMap<String, Learned>,
    /// typed -> intended -> counts (two levels: a lookup by `&str` allocates nothing)
    pairs: HashMap<String, HashMap<String, PairStats>>,
    sightings: HashMap<String, Sightings>,
    /// app key -> lowercase word -> confident sightings
    app_words: HashMap<String, HashMap<String, u32>>,
    /// topic groups: name -> app keys
    groups: Vec<(String, Vec<String>)>,
    session_lexicon: HashSet<String>,
    session_suppressed: HashSet<(String, String)>,
    session: u32,
    /// user-list comments and unknown lines, kept so a rewrite loses nothing
    user_list_extra: Vec<String>,
}

/// Looks like a password or key: 16+ chars mixing case, digits and symbols.
pub fn password_like(s: &str) -> bool {
    let n = s.chars().count();
    if n < 16 {
        return false;
    }
    let (mut lo, mut up, mut di, mut sy) = (false, false, false, false);
    for c in s.chars() {
        if c.is_lowercase() {
            lo = true;
        } else if c.is_uppercase() {
            up = true;
        } else if c.is_ascii_digit() {
            di = true;
        } else if !c.is_alphanumeric() {
            sy = true;
        }
    }
    lo && up && di && sy
}

fn lc(s: &str) -> String {
    s.chars().map(lower).collect()
}

fn decayed(count: f32, at: u64, now: u64, half_life_days: f32) -> f32 {
    if count <= 0.0 || now <= at {
        return count;
    }
    let days = (now - at) as f32 / 86_400.0;
    count * 0.5f32.powf(days / half_life_days.max(0.01))
}

impl Personal {
    pub fn new() -> Personal {
        Personal::default()
    }

    // --- the user's own list -------------------------------------------------------------

    /// Parse the user list: `word`, `Word!`, `typed => intended`, `# comment`. Merges into the
    /// current state (an earlier entry for the same word is replaced).
    pub fn load_user_list(&mut self, text: &str) {
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                self.user_list_extra.push(raw.to_string());
                continue;
            }
            if let Some((typed, intended)) = line.split_once("=>") {
                let (typed, intended) = (typed.trim(), intended.trim());
                if !typed.is_empty() && !intended.is_empty() {
                    self.rules.insert(lc(typed), intended.to_string());
                }
                continue;
            }
            if let Some(word) = line.strip_suffix('!') {
                let word = word.trim();
                if !word.is_empty() {
                    self.user_words.insert(lc(word), (word.to_string(), true));
                }
                continue;
            }
            if !line.contains(char::is_whitespace) {
                self.user_words.insert(lc(line), (line.to_string(), false));
            } else {
                self.user_list_extra.push(raw.to_string());
            }
        }
    }

    /// Write the user list back out: comments first, then words, forced casings, rules; sorted.
    pub fn user_list_text(&self) -> String {
        let mut out = String::new();
        for l in &self.user_list_extra {
            out.push_str(l);
            out.push('\n');
        }
        let mut words: Vec<&(String, bool)> = self.user_words.values().collect();
        words.sort();
        for (w, forced) in words {
            out.push_str(w);
            if *forced {
                out.push('!');
            }
            out.push('\n');
        }
        let mut rules: Vec<(&String, &String)> = self.rules.iter().collect();
        rules.sort();
        for (t, i) in rules {
            out.push_str(&format!("{t} => {i}\n"));
        }
        out
    }

    pub fn add_user_word(&mut self, word: &str, forced_casing: bool) {
        self.user_words.insert(lc(word), (word.to_string(), forced_casing));
    }

    pub fn add_rule(&mut self, typed: &str, intended: &str) {
        self.rules.insert(lc(typed), intended.to_string());
    }

    pub fn remove_user_word(&mut self, word: &str) -> bool {
        self.user_words.remove(&lc(word)).is_some()
    }

    // --- the learned store -----------------------------------------------------------------

    /// Serialise learned words, pairs, sightings, app lexicons and groups (tab-separated, one
    /// record per line, a letter tag first). Hand-editable; unknown lines are dropped on load.
    pub fn learned_text(&self) -> String {
        let mut out = String::from("# WinAutocorrect learned data. W word | P pair | S sightings | A app word | G group\n");
        let clean = |s: &str| !s.contains(['\t', '\n', '\r']);
        let mut ws: Vec<&Learned> = self.learned.values().collect();
        ws.sort_by(|a, b| a.word.cmp(&b.word));
        for w in ws {
            if !clean(&w.word) || w.group.as_deref().is_some_and(|g| !clean(g)) {
                continue;
            }
            out.push_str(&format!(
                "W\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                w.word,
                if w.forced_casing { 1 } else { 0 },
                w.source.tag(),
                w.count,
                w.first_seen,
                w.last_seen,
                w.group.as_deref().unwrap_or("")
            ));
        }
        let mut ps: Vec<((&String, &String), &PairStats)> = self.pairs.iter().flat_map(|(t, m)| m.iter().map(move |(i, s)| ((t, i), s))).collect();
        ps.sort_by(|a, b| a.0.cmp(&b.0));
        for ((t, i), s) in ps {
            if !clean(t) || !clean(i) {
                continue;
            }
            out.push_str(&format!("P\t{t}\t{i}\t{:.3}\t{}\t{}\t{:.3}\t{}\n", s.accepts, s.accepts_at, s.reverts, s.self_corrections, s.self_corrections_at));
        }
        let mut ss: Vec<(&String, &Sightings)> = self.sightings.iter().collect();
        ss.sort_by(|a, b| a.0.cmp(b.0));
        for (w, s) in ss {
            let cas: Vec<String> = s.casings.iter().map(|(c, n)| format!("{c}={n}")).collect();
            out.push_str(&format!("S\t{w}\t{}\t{}\t{}\t{}\n", s.confident, s.sessions, s.last_session, cas.join(",")));
        }
        let mut apps: Vec<(&String, &HashMap<String, u32>)> = self.app_words.iter().collect();
        apps.sort_by(|a, b| a.0.cmp(b.0));
        for (app, words) in apps {
            let mut ws: Vec<(&String, &u32)> = words.iter().collect();
            ws.sort();
            for (w, n) in ws {
                out.push_str(&format!("A\t{app}\t{w}\t{n}\n"));
            }
        }
        for (name, keys) in &self.groups {
            out.push_str(&format!("G\t{name}\t{}\n", keys.join(",")));
        }
        out
    }

    /// Load what `learned_text` wrote.
    pub fn load_learned(&mut self, text: &str) {
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.first().copied() {
                Some("W") if f.len() >= 7 => {
                    let Some(source) = Source::parse(f[3]) else { continue };
                    let w = Learned {
                        word: f[1].to_string(),
                        forced_casing: f[2] == "1",
                        source,
                        count: f[4].parse().unwrap_or(0),
                        first_seen: f[5].parse().unwrap_or(0),
                        last_seen: f[6].parse().unwrap_or(0),
                        group: f.get(7).filter(|g| !g.is_empty()).map(|g| g.to_string()),
                    };
                    self.learned.insert(lc(&w.word), w);
                }
                Some("P") if f.len() >= 8 => {
                    let accepts = f[3].parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0);
                    let self_corrections = f[6].parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0);
                    let s = PairStats {
                        accepts,
                        accepts_at: f[4].parse().unwrap_or(0),
                        reverts: f[5].parse().unwrap_or(0),
                        self_corrections,
                        self_corrections_at: f[7].parse().unwrap_or(0),
                    };
                    self.pairs.entry(f[1].to_string()).or_default().insert(f[2].to_string(), s);
                }
                Some("S") if f.len() >= 6 => {
                    let casings = f[5]
                        .split(',')
                        .filter_map(|kv| {
                            let (c, n) = kv.rsplit_once('=')?;
                            Some((c.to_string(), n.parse().ok()?))
                        })
                        .collect();
                    self.sightings.insert(
                        f[1].to_string(),
                        Sightings { confident: f[2].parse().unwrap_or(0), sessions: f[3].parse().unwrap_or(0), last_session: f[4].parse().unwrap_or(0), this_session: 0, casings },
                    );
                    if let Some(s) = self.sightings.get(f[1])
                        && s.last_session > self.session
                    {
                        self.session = s.last_session;
                    }
                }
                Some("A") if f.len() >= 4 => {
                    self.app_words.entry(f[1].to_string()).or_default().insert(f[2].to_string(), f[3].parse().unwrap_or(0));
                }
                Some("G") if f.len() >= 3 => {
                    let keys: Vec<String> = f[2].split(',').filter(|k| !k.is_empty()).map(|k| k.to_string()).collect();
                    if let Some(existing) = self.groups.iter_mut().find(|(n, _)| n == f[1]) {
                        existing.1 = keys;
                    } else {
                        self.groups.push((f[1].to_string(), keys));
                    }
                }
                _ => {}
            }
        }
    }

    // --- queries the engine makes on the hot path ------------------------------------------

    /// In the user list or learned (any source).
    #[inline]
    pub fn is_user_or_learned_word(&self, lower: &str) -> bool {
        self.user_words.contains_key(lower) || self.learned.contains_key(lower)
    }

    #[inline]
    pub fn in_session_lexicon(&self, lower: &str) -> bool {
        self.session_lexicon.contains(lower)
    }

    /// In the lexicon of this app or of any app grouped with it (enough confident sightings there).
    pub fn in_app_lexicon(&self, lower: &str, app: &str, p: &Params) -> bool {
        let has = |key: &str| self.app_words.get(key).is_some_and(|m| m.get(lower).is_some_and(|n| *n >= p.app_sightings));
        if has(app) {
            return true;
        }
        self.groups.iter().filter(|(_, keys)| keys.iter().any(|k| k == app)).any(|(_, keys)| keys.iter().any(|k| has(k)))
    }

    /// A `typed => intended` rule for this lowercase word.
    pub fn rule(&self, lower: &str) -> Option<&str> {
        self.rules.get(lower).map(|s| s.as_str())
    }

    /// The forced casing for this lowercase word (`iOS!`, or learned casing).
    pub fn forced_casing(&self, lower: &str) -> Option<&str> {
        if let Some((w, true)) = self.user_words.get(lower) {
            return Some(w);
        }
        if let Some(l) = self.learned.get(lower)
            && l.forced_casing
        {
            return Some(&l.word);
        }
        None
    }

    /// Confident sightings of this unknown word in the current session.
    pub fn session_sightings(&self, lower: &str) -> u32 {
        self.sightings.get(lower).map_or(0, |s| s.this_session)
    }

    /// The pair must not be applied: reverted this session, or reverted enough to be permanent.
    pub fn pair_suppressed(&self, typed_lower: &str, intended_lower: &str, p: &Params) -> bool {
        if !self.session_suppressed.is_empty() {
            let hit = if self.session_suppressed.len() <= 32 {
                self.session_suppressed.iter().any(|(a, b)| a == typed_lower && b == intended_lower)
            } else {
                self.session_suppressed.contains(&(typed_lower.to_string(), intended_lower.to_string()))
            };
            if hit {
                return true;
            }
        }
        if self.pairs.is_empty() {
            return false;
        }
        let stats = self.pair(typed_lower, intended_lower);
        stats.is_some_and(|s| s.reverts >= p.reverts_to_learn)
    }

    /// Decayed accept + self-correction count of a pair (a prior for the error model).
    pub fn pair_strength(&self, typed_lower: &str, intended_lower: &str, now: u64, p: &Params) -> f32 {
        if self.pairs.is_empty() {
            return 0.0;
        }
        let stats = self.pair(typed_lower, intended_lower);
        stats.map_or(0.0, |s| decayed(s.accepts, s.accepts_at, now, p.half_life_days) + decayed(s.self_corrections, s.self_corrections_at, now, p.half_life_days))
    }

    fn pair(&self, typed_lower: &str, intended_lower: &str) -> Option<&PairStats> {
        self.pairs.get(typed_lower).and_then(|m| m.get(intended_lower))
    }

    pub fn pair_stats(&self, typed_lower: &str, intended_lower: &str) -> Option<&PairStats> {
        self.pair(typed_lower, intended_lower)
    }

    pub fn learned(&self) -> impl Iterator<Item = &Learned> {
        self.learned.values()
    }

    /// Every user-added or learned word (for completion suggestions).
    pub fn all_words(&self) -> impl Iterator<Item = &str> {
        self.user_words.values().map(|(w, _)| w.as_str()).chain(self.learned.values().map(|l| l.word.as_str()))
    }

    pub fn learned_word(&self, lower: &str) -> Option<&Learned> {
        self.learned.get(lower)
    }

    pub fn session(&self) -> u32 {
        self.session
    }

    // --- events ----------------------------------------------------------------------------

    /// A new session: the session lexicon and suppressions are cleared.
    pub fn on_session_start(&mut self) {
        self.session += 1;
        self.session_lexicon.clear();
        self.session_suppressed.clear();
        for s in self.sightings.values_mut() {
            s.this_session = 0;
        }
    }

    /// A correction was applied and the user kept typing past the next boundary (accepted).
    pub fn on_correction(&mut self, typed: &str, corrected: &str, now: u64, p: &Params) {
        let s = self.pairs.entry(lc(typed)).or_default().entry(lc(corrected)).or_default();
        s.accepts = decayed(s.accepts, s.accepts_at, now, p.half_life_days) + 1.0;
        s.accepts_at = now;
        // (two words corrected together: their halves were no words of the user's. Without this,
        // `th ecat` typed a few times would teach "th")
        if typed.contains(' ') {
            for half in lc(typed).split(' ') {
                if let Some(s) = self.sightings.get_mut(half) {
                    s.confident = s.confident.saturating_sub(1);
                    s.this_session = s.this_session.saturating_sub(1);
                }
            }
        }
    }

    /// The user turned a correction down without keeping what they typed (they undid it, then
    /// edited the word): only the pair stops for this session. Nothing is counted and the typed
    /// word is not protected (it was a typo too).
    pub fn suppress_for_session(&mut self, typed: &str, corrected: &str) {
        self.session_suppressed.insert((lc(typed), lc(corrected)));
    }

    /// The user fixed `typed` into `intended` themselves (02 §3.1).
    pub fn on_self_correction(&mut self, typed: &str, intended: &str, now: u64, p: &Params) {
        let s = self.pairs.entry(lc(typed)).or_default().entry(lc(intended)).or_default();
        s.self_corrections = decayed(s.self_corrections, s.self_corrections_at, now, p.half_life_days) + 1.0;
        s.self_corrections_at = now;
    }

    /// The user undid a correction (Backspace right after, retyped the original, or Revert in the tray).
    pub fn on_revert(&mut self, typed: &str, corrected: &str, now: u64, p: &Params) -> RevertOutcome {
        let typed_l = lc(typed);
        let corrected_l = lc(corrected);
        if typed_l == corrected_l {
            // (a casing revert: retyping it all in caps or with its own capitals is unambiguous)
            if password_like(typed) {
                return RevertOutcome::Session;
            }
            let e = self.learned.entry(typed_l.clone()).or_insert_with(|| Learned {
                word: typed.to_string(),
                forced_casing: true,
                source: Source::Reverted,
                count: 0,
                first_seen: now,
                last_seen: now,
                group: None,
            });
            e.word = typed.to_string();
            e.forced_casing = casing(&typed.chars().collect::<Vec<_>>()) != Casing::Lower;
            e.count += 1;
            e.last_seen = now;
            return RevertOutcome::Casing(typed.to_string());
        }
        let key = (typed_l.clone(), corrected_l);
        let s = self.pairs.entry(key.0.clone()).or_default().entry(key.1.clone()).or_default();
        s.reverts += 1;
        let reverts = s.reverts;
        self.session_suppressed.insert(key);
        // (two words corrected together: the pair stops, neither half becomes a word)
        if password_like(typed) || typed.contains(' ') {
            return RevertOutcome::Session;
        }
        self.session_lexicon.insert(typed_l.clone());
        if reverts >= p.reverts_to_learn {
            let e = self.learned.entry(typed_l).or_insert_with(|| Learned {
                word: typed.to_string(),
                forced_casing: false,
                source: Source::Reverted,
                count: 0,
                first_seen: now,
                last_seen: now,
                group: None,
            });
            e.count += 1;
            e.last_seen = now;
            return RevertOutcome::Learned(typed.to_string());
        }
        RevertOutcome::Session
    }

    /// An unknown word was typed and left as is. `confident` from the typing stats (02 §3.6).
    pub fn on_unknown_typed(&mut self, word: &str, confident: bool, app: Option<&str>, now: u64, p: &Params) -> TypedOutcome {
        if password_like(word) || word.chars().count() < 2 {
            return TypedOutcome::Nothing;
        }
        let lower = lc(word);
        if self.is_user_or_learned_word(&lower) {
            return TypedOutcome::Nothing;
        }
        if !confident {
            return TypedOutcome::Nothing;
        }
        let session = self.session;
        let s = self.sightings.entry(lower.clone()).or_default();
        s.confident += 1;
        s.this_session += 1;
        if s.last_session != session || s.sessions == 0 {
            s.sessions += 1;
            s.last_session = session;
        }
        match s.casings.iter_mut().find(|(c, _)| c == word) {
            Some((_, n)) => *n += 1,
            None => s.casings.push((word.to_string(), 1)),
        }
        let promote = (s.confident >= p.confident_to_learn && s.sessions >= p.confident_sessions) || s.this_session >= p.confident_one_session;
        let mut outcome = TypedOutcome::Nothing;
        if promote {
            let total: u32 = s.casings.iter().map(|(_, n)| *n).sum();
            let (best, best_n) = s.casings.iter().max_by_key(|(_, n)| *n).cloned().unwrap_or((word.to_string(), 1));
            let shape = casing(&best.chars().collect::<Vec<_>>());
            let forced = best_n as f32 >= 0.8 * total as f32 && matches!(shape, Casing::Mixed | Casing::Upper);
            self.learned.insert(
                lower.clone(),
                Learned { word: best.clone(), forced_casing: forced, source: Source::ConfidentUse, count: total, first_seen: now, last_seen: now, group: None },
            );
            self.sightings.remove(&lower);
            outcome = TypedOutcome::Learned { word: best, forced_casing: forced };
        }
        if let Some(app) = app {
            let n = self.app_words.entry(app.to_string()).or_default().entry(lower.clone()).or_insert(0);
            // (the entry counts confident sightings; the word protects at `app_sightings`)
            *n += 1;
            if *n == p.app_sightings && outcome == TypedOutcome::Nothing {
                outcome = TypedOutcome::AppWord(word.to_string());
            }
        }
        outcome
    }

    // --- management ------------------------------------------------------------------------

    /// Forget everything typing alone taught (words learned from confident use, the sightings
    /// counted toward it, the app words). What reverts, imports and the user's list taught stays.
    /// Returns the number of learned words dropped.
    pub fn forget_typed(&mut self) -> usize {
        let before = self.learned.len();
        self.learned.retain(|_, l| l.source != Source::ConfidentUse);
        self.sightings.clear();
        self.app_words.clear();
        before - self.learned.len()
    }

    pub fn add_learned(&mut self, word: &str, source: Source, forced_casing: bool, group: Option<&str>, now: u64) {
        if password_like(word) {
            return;
        }
        self.learned.insert(
            lc(word),
            Learned { word: word.to_string(), forced_casing, source, count: 1, first_seen: now, last_seen: now, group: group.map(|g| g.to_string()) },
        );
    }

    pub fn remove_learned(&mut self, word: &str) -> bool {
        self.learned.remove(&lc(word)).is_some()
    }

    /// Remove every word imported under a group name.
    pub fn remove_group(&mut self, group: &str) -> usize {
        let before = self.learned.len();
        self.learned.retain(|_, l| l.group.as_deref() != Some(group));
        before - self.learned.len()
    }

    /// Define a topic group: the app keys in it protect each other's words.
    pub fn set_group(&mut self, name: &str, keys: &[&str]) {
        self.groups.retain(|(n, _)| n != name);
        self.groups.push((name.to_string(), keys.iter().map(|k| k.to_string()).collect()));
    }

    pub fn add_app_word(&mut self, app: &str, word: &str, p: &Params) {
        self.app_words.entry(app.to_string()).or_default().insert(lc(word), p.app_sightings);
    }

    /// Words known for an app key (count >= threshold).
    pub fn app_lexicon(&self, app: &str, p: &Params) -> Vec<&str> {
        self.app_words.get(app).map(|m| m.iter().filter(|(_, n)| **n >= p.app_sightings).map(|(w, _)| w.as_str()).collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> Params {
        Params::default()
    }

    #[test]
    fn the_user_list_format_both_ways() {
        let mut m = Personal::new();
        m.load_user_list("# my words\nThrallmar\niOS!\nteh => the\n pcq =>  parce que \nBridgeControl!\n\nnot a single word\n");
        assert!(m.is_user_or_learned_word("thrallmar"));
        assert_eq!(m.forced_casing("ios"), Some("iOS"));
        assert_eq!(m.forced_casing("thrallmar"), None);
        assert_eq!(m.rule("teh"), Some("the"));
        assert_eq!(m.rule("pcq"), Some("parce que"));
        assert_eq!(m.forced_casing("bridgecontrol"), Some("BridgeControl"));
        let text = m.user_list_text();
        assert!(text.starts_with("# my words\n"));
        assert!(text.contains("\niOS!\n"));
        assert!(text.contains("\nThrallmar\n"));
        assert!(text.contains("\npcq => parce que\n"));
        assert!(text.contains("not a single word"), "unknown lines are kept");
        let mut again = Personal::new();
        again.load_user_list(&text);
        assert_eq!(again.user_list_text(), text);
    }

    #[test]
    fn one_revert_suppresses_for_the_session_two_make_it_permanent() {
        let mut m = Personal::new();
        m.on_session_start();
        assert_eq!(m.on_revert("Thorne", "Throne", 1000, &p()), RevertOutcome::Session);
        assert!(m.pair_suppressed("thorne", "throne", &p()));
        assert!(m.in_session_lexicon("thorne"));
        assert!(!m.is_user_or_learned_word("thorne"));
        m.on_session_start();
        assert!(!m.pair_suppressed("thorne", "throne", &p()), "a new session forgets the suppression");
        assert!(!m.in_session_lexicon("thorne"));
        assert_eq!(m.on_revert("Thorne", "Throne", 2000, &p()), RevertOutcome::Learned("Thorne".into()));
        assert!(m.is_user_or_learned_word("thorne"));
        assert!(m.pair_suppressed("thorne", "throne", &p()));
        let l = m.learned_word("thorne").unwrap();
        assert_eq!(l.source, Source::Reverted);
        assert_eq!(l.word, "Thorne");
        assert!(!l.forced_casing);
        m.on_session_start();
        assert!(m.pair_suppressed("thorne", "throne", &p()), "permanent across sessions");
    }

    #[test]
    fn a_casing_revert_is_learned_at_once() {
        let mut m = Personal::new();
        m.on_session_start();
        assert_eq!(m.on_revert("MKO", "Mko", 1, &p()), RevertOutcome::Casing("MKO".into()));
        assert_eq!(m.forced_casing("mko"), Some("MKO"));
        assert!(m.is_user_or_learned_word("mko"));
    }

    #[test]
    fn a_reverted_pair_of_words_stops_without_becoming_a_word() {
        let mut m = Personal::new();
        m.on_session_start();
        for _ in 0..3 {
            assert_eq!(m.on_revert("un epomme", "une pomme", 1, &p()), RevertOutcome::Session);
        }
        assert!(m.pair_suppressed("un epomme", "une pomme", &p()));
        assert!(!m.in_session_lexicon("un epomme") && !m.is_user_or_learned_word("un epomme"));
        m.on_session_start();
        assert!(m.pair_suppressed("un epomme", "une pomme", &p()), "reverted often enough: for good");
    }

    #[test]
    fn the_revert_count_is_a_setting() {
        let mut m = Personal::new();
        let mut pp = p();
        pp.reverts_to_learn = 1;
        m.on_session_start();
        assert_eq!(m.on_revert("mko", "mo", 1, &pp), RevertOutcome::Learned("mko".into()));
    }

    #[test]
    fn confident_use_promotes_after_three_sightings_in_two_sessions() {
        let mut m = Personal::new();
        m.on_session_start();
        assert_eq!(m.on_unknown_typed("Veyrith", true, None, 1, &p()), TypedOutcome::Nothing);
        assert_eq!(m.session_sightings("veyrith"), 1);
        assert_eq!(m.on_unknown_typed("Veyrith", true, None, 2, &p()), TypedOutcome::Nothing);
        assert_eq!(m.on_unknown_typed("Veyrith", true, None, 3, &p()), TypedOutcome::Nothing, "three in one session is not enough");
        m.on_session_start();
        assert_eq!(m.session_sightings("veyrith"), 0);
        let out = m.on_unknown_typed("Veyrith", true, None, 4, &p());
        assert_eq!(out, TypedOutcome::Learned { word: "Veyrith".into(), forced_casing: false }, "Capitalised is not a forced casing");
        assert!(m.is_user_or_learned_word("veyrith"));
        assert_eq!(m.learned_word("veyrith").unwrap().source, Source::ConfidentUse);
    }

    #[test]
    fn five_in_one_session_also_promote_and_consistent_inner_caps_force_the_casing() {
        let mut m = Personal::new();
        m.on_session_start();
        for i in 0..4 {
            assert_eq!(m.on_unknown_typed("BridgeControl", true, None, i, &p()), TypedOutcome::Nothing);
        }
        assert_eq!(m.on_unknown_typed("BridgeControl", true, None, 9, &p()), TypedOutcome::Learned { word: "BridgeControl".into(), forced_casing: true });
        assert_eq!(m.forced_casing("bridgecontrol"), Some("BridgeControl"));
    }

    #[test]
    fn hesitant_typing_and_passwords_are_not_counted() {
        let mut m = Personal::new();
        m.on_session_start();
        for i in 0..10 {
            assert_eq!(m.on_unknown_typed("Veyrith", false, None, i, &p()), TypedOutcome::Nothing);
            assert_eq!(m.on_unknown_typed("Xk9$mQ2!vL7#pR4z", true, None, i, &p()), TypedOutcome::Nothing);
        }
        assert!(!m.is_user_or_learned_word("veyrith"));
        assert!(!m.is_user_or_learned_word("xk9$mq2!vl7#pr4z"));
        assert!(password_like("Xk9$mQ2!vL7#pR4zA"));
        assert!(!password_like("Thrallmar"));
        assert!(!password_like("BridgeControl2024"), "no symbol");
        assert_eq!(m.on_revert("Xk9$mQ2!vL7#pR4z", "x", 1, &p()), RevertOutcome::Session);
        assert_eq!(m.on_revert("Xk9$mQ2!vL7#pR4z", "x", 1, &p()), RevertOutcome::Session, "never learned");
    }

    #[test]
    fn app_lexicons_and_topic_groups_protect_each_other() {
        let mut m = Personal::new();
        m.on_session_start();
        assert_eq!(m.on_unknown_typed("Thrallmar", true, Some("Wow.exe"), 1, &p()), TypedOutcome::Nothing);
        assert!(!m.in_app_lexicon("thrallmar", "Wow.exe", &p()), "one sighting is not membership");
        assert_eq!(m.on_unknown_typed("Thrallmar", true, Some("Wow.exe"), 2, &p()), TypedOutcome::AppWord("Thrallmar".into()));
        assert!(m.in_app_lexicon("thrallmar", "Wow.exe", &p()));
        assert!(!m.in_app_lexicon("thrallmar", "Discord.exe", &p()));
        m.set_group("WoW / roleplay", &["Wow.exe", "Discord.exe"]);
        assert!(m.in_app_lexicon("thrallmar", "Discord.exe", &p()));
        assert!(!m.in_app_lexicon("thrallmar", "WINWORD.EXE", &p()));
        assert_eq!(m.app_lexicon("Wow.exe", &p()), vec!["thrallmar"]);
    }

    #[test]
    fn accepts_decay_with_a_sixty_day_half_life_and_reverts_do_not() {
        let mut m = Personal::new();
        let day = 86_400u64;
        m.on_correction("teh", "the", 0, &p());
        m.on_correction("teh", "the", 0, &p());
        assert!((m.pair_strength("teh", "the", 0, &p()) - 2.0).abs() < 1e-5);
        assert!((m.pair_strength("teh", "the", 60 * day, &p()) - 1.0).abs() < 1e-5);
        m.on_correction("teh", "the", 60 * day, &p());
        assert!((m.pair_strength("teh", "the", 60 * day, &p()) - 2.0).abs() < 1e-5);
        m.on_revert("teh", "the", 60 * day, &p());
        assert_eq!(m.pair_stats("teh", "the").unwrap().reverts, 1);
        assert_eq!(m.pair_stats("teh", "the").unwrap().reverts, 1);
    }

    #[test]
    fn the_learned_store_round_trips() {
        let mut m = Personal::new();
        m.on_session_start();
        m.on_revert("Thorne", "Throne", 10, &p());
        m.on_session_start();
        m.on_revert("Thorne", "Throne", 20, &p());
        m.on_correction("teh", "the", 30, &p());
        m.on_unknown_typed("Veyrith", true, Some("Wow.exe"), 40, &p());
        m.on_unknown_typed("Veyrith", true, Some("Wow.exe"), 41, &p());
        m.set_group("WoW", &["Wow.exe", "Discord.exe"]);
        m.add_learned("Kael'thas", Source::Imported, false, Some("names.lua"), 50);
        let text = m.learned_text();
        let mut back = Personal::new();
        back.load_learned(&text);
        assert_eq!(back.learned_text(), text);
        assert!(back.is_user_or_learned_word("thorne"));
        assert!(back.is_user_or_learned_word("kael'thas"));
        assert_eq!(back.pair_stats("thorne", "throne").unwrap().reverts, 2);
        assert!((back.pair_strength("teh", "the", 30, &p()) - 1.0).abs() < 1e-5);
        assert!(back.in_app_lexicon("veyrith", "Discord.exe", &p()));
        assert_eq!(back.session(), 2, "the session counter continues");
        assert_eq!(back.remove_group("names.lua"), 1);
        assert!(!back.is_user_or_learned_word("kael'thas"));
    }
}
