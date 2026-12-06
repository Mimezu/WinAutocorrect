//! The words the user writes one after another, for suggestions: how often word C followed
//! "A B" and followed "B", counted once for all apps and once for the app they were typed in
//! (a Slack message is not a Word document, and both still teach the global table).
//! Only runs of known words are counted (the caller checks), never a word on its own, and the
//! tables are never read by correction: a typo is never protected by being here.
//! Caps: 8 followers per context; 30 000 contexts globally, 8 000 per app, 40 apps; the least
//! used go first. Stored with `learned.dat`'s encryption (SPEC §11).
//! Pure parts (tested): counting, caps, the text format. Doc: docs/ENGINE.md §9.

use std::collections::HashMap;

/// The table key of the global table.
pub const GLOBAL: &str = "";
/// The context word of a sentence start.
pub const START: &str = "^";

const MAX_FOLLOWERS: usize = 8;
const CAP_GLOBAL: usize = 30_000;
const CAP_APP: usize = 8_000;
const MAX_APPS: usize = 40;

#[derive(Clone, Debug, Default)]
struct Table {
    /// context ("b" or "a b") -> followers, most counted first
    ctx: HashMap<String, Vec<(String, f32)>>,
    /// Words counted in this table (for dropping the least used app).
    total: f32,
}

impl Table {
    fn add(&mut self, ctx: String, word: &str, cap: usize) {
        let list = self.ctx.entry(ctx).or_default();
        match list.iter_mut().position(|(w, _)| w == word) {
            Some(i) => list[i].1 += 1.0,
            None => {
                if list.len() >= MAX_FOLLOWERS {
                    list.pop();
                }
                list.push((word.to_string(), 1.0));
            }
        }
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.total += 1.0;
        if self.ctx.len() > cap {
            self.prune(cap * 9 / 10);
        }
    }

    /// Keep the `keep` contexts with the most counts.
    fn prune(&mut self, keep: usize) {
        let mut sums: Vec<(f32, String)> = self.ctx.iter().map(|(k, v)| (v.iter().map(|x| x.1).sum(), k.clone())).collect();
        sums.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, k) in sums.into_iter().skip(keep) {
            self.ctx.remove(&k);
        }
    }
}

/// The phrase tables: the global one (key `GLOBAL`) and one per app.
#[derive(Clone, Debug, Default)]
pub struct Phrases {
    tables: HashMap<String, Table>,
    dirty: bool,
}

impl Phrases {
    pub fn new() -> Phrases {
        Phrases::default()
    }

    /// Count one run of lowercase words typed one after another (no punctuation between
    /// them). A run that starts a sentence begins with `START`.
    pub fn learn(&mut self, run: &[String], app: Option<&str>) {
        if run.len() < 2 {
            return;
        }
        let app = app.filter(|a| !a.is_empty());
        for i in 1..run.len() {
            let word = &run[i];
            if word == START {
                continue;
            }
            let b = &run[i - 1];
            let tri = (i >= 2).then(|| format!("{} {}", run[i - 2], b));
            for key in [Some(GLOBAL), app].into_iter().flatten() {
                if key != GLOBAL && !self.tables.contains_key(key) && self.tables.len() > MAX_APPS {
                    self.drop_least_used_app();
                }
                let cap = if key == GLOBAL { CAP_GLOBAL } else { CAP_APP };
                let t = self.tables.entry(key.to_string()).or_default();
                t.add(b.clone(), word, cap);
                if let Some(tri) = &tri {
                    t.add(tri.clone(), word, cap);
                }
            }
        }
        self.dirty = true;
    }

    fn drop_least_used_app(&mut self) {
        let least = self.tables.iter().filter(|(k, _)| !k.is_empty()).min_by(|a, b| a.1.total.total_cmp(&b.1.total)).map(|(k, _)| k.clone());
        if let Some(k) = least {
            self.tables.remove(&k);
        }
    }

    /// The followers of a context ("b" or "a b") in a table (`GLOBAL` or an app key).
    pub fn followers(&self, table: &str, ctx: &str) -> &[(String, f32)] {
        self.tables.get(table).and_then(|t| t.ctx.get(ctx)).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn is_empty(&self) -> bool {
        self.tables.values().all(|t| t.ctx.is_empty())
    }

    /// Contexts counted, all tables.
    pub fn len(&self) -> usize {
        self.tables.values().map(|t| t.ctx.len()).sum()
    }

    /// Changed since the last `take_dirty`.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Forget everything (Privacy page), or one app's table.
    pub fn clear(&mut self, app: Option<&str>) {
        match app {
            Some(a) => {
                self.tables.remove(a);
            }
            None => self.tables.clear(),
        }
        self.dirty = true;
    }

    /// The text form: `P \t app \t context \t word \t count`, one line per follower.
    pub fn to_text(&self) -> String {
        let mut out = String::from("# WinAutocorrect phrases\n");
        let mut keys: Vec<&String> = self.tables.keys().collect();
        keys.sort();
        for k in keys {
            let t = &self.tables[k];
            let mut ctxs: Vec<&String> = t.ctx.keys().collect();
            ctxs.sort();
            for c in ctxs {
                for (w, n) in &t.ctx[c] {
                    out.push_str(&format!("P\t{k}\t{c}\t{w}\t{n}\n"));
                }
            }
        }
        out
    }

    /// Read the text form back (unknown or damaged lines are skipped).
    pub fn from_text(text: &str) -> Phrases {
        let mut p = Phrases::new();
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() != 5 || f[0] != "P" {
                continue;
            }
            let Ok(n) = f[4].parse::<f32>() else { continue };
            if n.is_nan() || n <= 0.0 || f[2].is_empty() || f[3].is_empty() {
                continue;
            }
            let t = p.tables.entry(f[1].to_string()).or_default();
            let list = t.ctx.entry(f[2].to_string()).or_default();
            if list.len() < MAX_FOLLOWERS {
                list.push((f[3].to_string(), n));
                list.sort_by(|a, b| b.1.total_cmp(&a.1));
            }
            t.total += n;
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn a_run_counts_globally_and_for_its_app() {
        let mut p = Phrases::new();
        p.learn(&run("^ thanks for your help"), Some("slack"));
        p.learn(&run("thanks for your time"), Some("word"));
        assert_eq!(p.followers(GLOBAL, "for"), &[("your".to_string(), 2.0)]);
        assert_eq!(p.followers(GLOBAL, "^"), &[("thanks".to_string(), 1.0)]);
        assert_eq!(p.followers("slack", "for your"), &[("help".to_string(), 1.0)]);
        assert_eq!(p.followers("word", "for your"), &[("time".to_string(), 1.0)]);
        assert_eq!(p.followers(GLOBAL, "for your").len(), 2);
        assert!(p.followers("slack", "your").iter().all(|(w, _)| w != "time"), "an app sees only its own");
        assert!(p.take_dirty());
    }

    #[test]
    fn followers_are_capped_and_sorted() {
        let mut p = Phrases::new();
        for w in ["a", "b", "c", "d", "e", "f", "g", "h", "i"] {
            p.learn(&run(&format!("x {w}")), None);
        }
        p.learn(&run("x b"), None);
        let f = p.followers(GLOBAL, "x");
        assert_eq!(f.len(), MAX_FOLLOWERS);
        assert_eq!(f[0].0, "b", "the most counted first");
    }

    #[test]
    fn the_text_form_round_trips() {
        let mut p = Phrases::new();
        p.learn(&run("^ see you tomorrow"), Some("slack"));
        let q = Phrases::from_text(&p.to_text());
        assert_eq!(q.to_text(), p.to_text());
        assert_eq!(q.followers("slack", "see you"), &[("tomorrow".to_string(), 1.0)]);
        assert!(Phrases::from_text("junk\nP\ta\tb\n").is_empty());
    }

    #[test]
    fn contexts_are_capped() {
        let mut t = Table::default();
        for i in 0..200 {
            t.add(format!("c{i}"), "w", 100);
        }
        assert!(t.ctx.len() <= 100);
    }
}
