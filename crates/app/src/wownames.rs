//! Names from World of Warcraft SavedVariables (`WTF\Account\...\SavedVariables\*.lua`), read
//! only, for the first-run import (SPEC §5 "M1 result": the user's own WoW names were mangled
//! at 10 per 1,000 on first sighting). Sources, strongest first: the per-character folders
//! (`Account/<acct>/<Realm>/<Character>`), then a pure tokenizer over the Lua text that keeps
//! names in name positions only: `Name-Realm` / `Name - Realm` table keys (how addons key
//! per-character data), keys of a table named like `names`, `players`, `members`..., and the
//! value of a `name`, `player`, `sender`, `realm`, `guild`... field. Most table keys are addon
//! settings, so a plain key is not a name. A name is 3-16 letters (accents allowed), a capital
//! first, no capital inside except right after an apostrophe (Quel'Thalas; SkinID and
//! MoonGuard are setting keys, and the engine leaves inner capitals alone anyway), not a
//! lexicon word. Nothing is saved here: the settings page shows the list first.
//! Pure parts (tested): the tokenizer, the shape rule, the positions, the merge.
//! Doc: docs/APP.md.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Fields whose string value is a name.
const NAME_FIELDS: &[&str] = &[
    "name", "player", "sender", "author", "realm", "guild", "character", "char", "toon", "owner", "target", "leader", "playername", "charname", "guildname", "realmname", "from", "to", "who", "npc", "boss", "inviter", "master", "alt", "main", "unit", "pet", "creator", "seller", "buyer", "winner", "lastseen", "mentor",
];

/// Tables whose keys are names.
const NAME_TABLES: &[&str] = &["names", "players", "characters", "chars", "toons", "alts", "members", "roster", "friends", "people", "contacts", "guildies", "guildmembers", "whispers", "ignore", "ignored", "blacklist", "rivals", "companions"];

/// The WoW client folders looked at, under the install root (live clients only: archives and
/// test realms hold old names).
pub const CLIENTS: &[&str] = &["_forever_", "_retail_", "_classic_", "_classic_era_"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    /// Times seen anywhere.
    pub count: u32,
    /// Times seen as a table key or a name field's value.
    pub name_like: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Harvest {
    counts: HashMap<String, Candidate>,
    pub files: usize,
}

impl Harvest {
    /// Count the names in one file's text.
    pub fn add_text(&mut self, text: &str) {
        self.files += 1;
        for (s, name_like) in strings(text) {
            if !name_like {
                continue;
            }
            for part in split_name(&s) {
                let e = self.counts.entry(part.to_string()).or_insert_with(|| Candidate { name: part.to_string(), ..Default::default() });
                e.count += 1;
                if name_like {
                    e.name_like += 1;
                }
            }
        }
    }

    /// A character's own folder: the character and its realm (the strongest source).
    pub fn add_character(&mut self, realm: &str, character: &str) {
        for part in [character, realm] {
            for p in split_name(part) {
                let e = self.counts.entry(p.to_string()).or_insert_with(|| Candidate { name: p.to_string(), ..Default::default() });
                e.count += 1;
                e.name_like += 1;
            }
        }
    }

    /// The candidates: name-shaped, not a lexicon word (`is_word`), seen in a name position;
    /// most seen first.
    pub fn candidates(&self, is_word: &dyn Fn(&str) -> bool) -> Vec<Candidate> {
        let mut v: Vec<Candidate> = self.counts.values().filter(|c| c.name_like > 0 && !is_word(&c.name.to_lowercase())).cloned().collect();
        v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        v
    }
}

/// `Name-Realm` -> both parts; a name-like field may hold up to three name-shaped words
/// ("Kael'thas Sunstrider"). Each part must have the name shape.
fn split_name(s: &str) -> Vec<&str> {
    // ("Name - Realm", AceDB's profile key, is "Name-Realm")
    if let Some((a, b)) = s.split_once(" - ")
        && is_name_shaped(a)
        && b.split(' ').all(is_name_shaped)
    {
        let mut v = vec![a];
        v.extend(b.split(' '));
        return v;
    }
    let words: Vec<&str> = s.split(' ').collect();
    if words.len() > 3 {
        return vec![];
    }
    let mut out = vec![];
    for w in words {
        let parts: Vec<&str> = w.split('-').collect();
        if parts.len() > 2 || !parts.iter().all(|p| is_name_shaped(p)) {
            return vec![];
        }
        out.extend(parts);
    }
    out
}

/// A character key: `Name-Realm` or `Name - Realm`, both parts name-shaped.
fn is_character_key(s: &str) -> bool {
    s.contains('-') && split_name(s).len() >= 2
}

/// 3-16 letters (an inner apostrophe allowed: Kel'Thuzad), a capital first, not ALL-CAPS, no
/// capital inside except right after an apostrophe (Quel'Thalas yes, SkinID no).
pub fn is_name_shaped(s: &str) -> bool {
    let mut letters = 0;
    let mut lower = false;
    let mut first = true;
    let mut prev_apos = false;
    for c in s.chars() {
        if c == '\'' || c == '’' {
            if first || prev_apos {
                return false;
            }
            prev_apos = true;
            continue;
        }
        let after_apos = prev_apos;
        prev_apos = false;
        if !c.is_alphabetic() {
            return false;
        }
        if first {
            if !c.is_uppercase() {
                return false;
            }
            first = false;
        } else if c.is_lowercase() {
            lower = true;
        } else if !after_apos {
            return false;
        }
        letters += 1;
    }
    !prev_apos && (3..=16).contains(&letters) && lower
}

/// Every string literal in the Lua text with "is it in a name-like position": a table key
/// (`["Name"] =`) or the value of a name field (`["name"] = "..."`, `name = "..."`).
pub fn strings(text: &str) -> Vec<(String, bool)> {
    let mut out = vec![];
    let b = text.as_bytes();
    let mut i = 0;
    // the last key seen before `=` (lowercased), and whether the current string sits in brackets
    let mut last_key: Option<String> = None;
    let mut after_eq = false;
    let mut in_brackets = false;
    // the key of each open table (`["names"] = {` pushes "names")
    let mut tables: Vec<Option<String>> = vec![];
    while i < b.len() {
        let c = b[i];
        match c {
            b'-' if b.get(i + 1) == Some(&b'-') => {
                // a comment to the end of the line
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' | b'\'' => {
                let (s, next) = read_string(text, i);
                i = next;
                if in_brackets {
                    // ["Name"] = ... : a key (decided when `]` `=` follow)
                    let rest = text[i..].trim_start();
                    if rest.starts_with(']') && rest[1..].trim_start().starts_with('=') {
                        let in_name_table = tables.last().and_then(|k| k.as_deref()).is_some_and(|k| NAME_TABLES.contains(&k));
                        out.push((s.clone(), in_name_table || is_character_key(&s)));
                        last_key = Some(s.to_lowercase());
                        continue;
                    }
                }
                let name_like = after_eq && last_key.as_deref().is_some_and(|k| NAME_FIELDS.contains(&k.trim_end_matches(|c: char| c.is_ascii_digit())));
                out.push((s, name_like));
                after_eq = false;
                continue;
            }
            b'[' if b.get(i + 1) == Some(&b'[') => {
                // a long string [[...]]: skipped (logs, not names)
                if let Some(end) = text[i + 2..].find("]]") {
                    i += 2 + end + 2;
                } else {
                    i = b.len();
                }
                continue;
            }
            b'[' => in_brackets = true,
            b']' => in_brackets = false,
            b'=' => after_eq = true,
            b'{' => {
                tables.push(if after_eq { last_key.take() } else { None });
                after_eq = false;
            }
            b'}' => {
                tables.pop();
                after_eq = false;
                last_key = None;
            }
            b',' | b'\n' => {
                after_eq = false;
                if c != b'\n' {
                    last_key = None;
                }
            }
            _ if c.is_ascii_alphabetic() || c == b'_' => {
                // an identifier key: name = "..."
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let rest = text[i..].trim_start();
                if rest.starts_with('=') && !rest.starts_with("==") {
                    last_key = Some(text[start..i].to_lowercase());
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Read a quoted string starting at byte `start`; returns the text and the index after it.
/// Lua's `\ddd` escapes are bytes (WoW writes UTF-8 as `\195\169`), decoded at the end.
fn read_string(text: &str, start: usize) -> (String, usize) {
    let b = text.as_bytes();
    let quote = b[start];
    let mut i = start + 1;
    let mut out: Vec<u8> = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c == quote {
            return (String::from_utf8_lossy(&out).into_owned(), i + 1);
        }
        if c == b'\\' {
            i += 1;
            match b.get(i) {
                Some(b'n') => out.push(b'\n'),
                Some(b't') => out.push(b'\t'),
                Some(d) if d.is_ascii_digit() => {
                    let mut n = 0u32;
                    let mut k = 0;
                    while k < 3 && i < b.len() && b[i].is_ascii_digit() {
                        n = n * 10 + (b[i] - b'0') as u32;
                        i += 1;
                        k += 1;
                    }
                    out.push(n.min(255) as u8);
                    continue;
                }
                Some(&x) => out.push(x),
                None => break,
            }
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    (String::from_utf8_lossy(&out).into_owned(), i)
}

/// Every SavedVariables file under a WoW install root: `<root>\<client>\WTF\Account\*\SavedVariables\*.lua`
/// and `...\Account\*\*\*\SavedVariables\*.lua` (per character), for every client folder present.
pub fn saved_variables_files(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for client in CLIENTS {
        let account = root.join(client).join("WTF").join("Account");
        for acc in dirs(&account) {
            out.extend(lua_files(&acc.join("SavedVariables")));
            for realm in dirs(&acc) {
                for ch in dirs(&realm) {
                    out.extend(lua_files(&ch.join("SavedVariables")));
                }
            }
        }
    }
    out.sort();
    out
}

fn dirs(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default()
}

fn lua_files(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lua"))).collect()).unwrap_or_default()
}

/// Harvest every file (read-only; files over 32 MB are skipped).
pub fn harvest(files: &[PathBuf]) -> Harvest {
    let mut h = Harvest::default();
    let mut characters = std::collections::HashSet::new();
    for f in files {
        // .../Account/<acct>/<Realm>/<Character>/SavedVariables/x.lua: the folder names
        let comps: Vec<String> = f.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if let Some(i) = comps.iter().rposition(|c| c.eq_ignore_ascii_case("Account"))
            && comps.len() == i + 6
            && comps[i + 4].eq_ignore_ascii_case("SavedVariables")
            && characters.insert((comps[i + 2].clone(), comps[i + 3].clone()))
        {
            h.add_character(&comps[i + 2], &comps[i + 3]);
        }
        if std::fs::metadata(f).is_ok_and(|m| m.len() > 32 << 20) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(f) {
            h.add_text(&text);
        }
    }
    h
}

/// The default install root.
pub fn default_root() -> PathBuf {
    PathBuf::from(r"C:\games\World of Warcraft")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"
MyAddonDB = {
	["profiles"] = {
		["Default"] = {
			["names"] = {
				["Veyrith"] = true,
				["Dovrek-Whitemane"] = 3,
				["Korrigan"] = {
					["seen"] = 2,
				},
			},
			["player"] = "Tessk-Mal'Ganis",
			["guild"] = "Dawn Riders",
			["log"] = {
				"Veyrith says hi",
				"Brakkar",
				"Brakkar",
				"Orgrimmar",
				"lowercase",
				"ALLCAPS",
				"Xy",
			},
			["count"] = 42,
			["target"] = "Kael'thas Sunstrider",
			["note"] = "the quick brown fox",
			["sender"] = "Unkn\195\182wn",
			["SkinID"] = 3,
			["UseScale"] = true,
		},
		["Orvanith - Stormrage"] = {
		},
	},
	["version"] = "1.2.3",
}
"#;

    fn no_words(_: &str) -> bool {
        false
    }

    #[test]
    fn table_keys_and_name_fields_are_name_like_and_realms_split() {
        let mut h = Harvest::default();
        h.add_text(FIXTURE);
        let c = h.candidates(&no_words);
        let get = |n: &str| c.iter().find(|x| x.name == n).cloned();
        assert_eq!(get("Veyrith"), Some(Candidate { name: "Veyrith".into(), count: 1, name_like: 1 }), "a key of a `names` table; the log sentence has spaces");
        assert_eq!(get("Dovrek").map(|c| c.name_like), Some(1), "Name-Realm: the name");
        assert_eq!(get("Whitemane").map(|c| c.name_like), Some(1), "and the realm");
        assert_eq!(get("Tessk").map(|c| c.name_like), Some(1), "the player field");
        assert_eq!(get("Mal'Ganis").map(|c| c.name_like), Some(1), "a realm with an apostrophe");
        assert_eq!(get("Korrigan").map(|c| c.name_like), Some(1));
        assert_eq!(get("Brakkar"), None, "a list value is not a name position, however often");
        assert_eq!(get("Orgrimmar"), None);
        assert_eq!(get("Dawn").map(|c| c.name_like), Some(1), "a two-word guild name");
        assert_eq!(get("Riders").map(|c| c.name_like), Some(1));
        assert_eq!(get("Kael'thas").map(|c| c.name_like), Some(1));
        assert_eq!(get("Sunstrider").map(|c| c.name_like), Some(1));
        assert_eq!(get("Unknöwn").map(|c| c.name_like), Some(1), "decimal escapes decode");
        assert_eq!(get("Orvanith").map(|c| c.name_like), Some(1), "an AceDB `Name - Realm` profile key");
        assert_eq!(get("Stormrage").map(|c| c.name_like), Some(1));
        for bad in ["lowercase", "ALLCAPS", "Xy", "the", "quick", "Default", "profiles", "names", "seen", "count", "SkinID", "UseScale", "Brakkar"] {
            assert!(get(bad).is_none(), "{bad}: a setting key, a list value or not name-shaped");
        }
        let filtered = h.candidates(&|w| w == "dawn" || w == "riders");
        assert!(filtered.iter().all(|c| c.name != "Dawn" && c.name != "Riders"), "lexicon words are left out");
        assert!(filtered.windows(2).all(|w| w[0].count >= w[1].count), "most seen first");
    }

    #[test]
    fn the_name_shape() {
        for ok in ["Veyrith", "Kel'Thuzad", "Thrallmar", "Élodie", "Abc", "Sixteenletters16".trim_end_matches("16").to_string().as_str()] {
            assert!(is_name_shaped(ok), "{ok}");
        }
        assert!(is_name_shaped("Quel'Thalas"), "a capital right after an apostrophe");
        for bad in ["Ab", "veyrith", "VEYRITH", "Name1", "Na me", "'Kel", "Kel'", "Kel''Thuzad", "Seventeenlettersx", "Mc-Donald", "", "SkinID", "MoonGuard", "ElvUIesque"] {
            assert!(!is_name_shaped(bad), "{bad}");
        }
        assert_eq!(split_name("Dovrek-Whitemane"), vec!["Dovrek", "Whitemane"]);
        assert!(split_name("A-B-C").is_empty());
        assert!(split_name("one two three four").is_empty());
    }

    #[test]
    fn identifier_keys_escapes_comments_and_long_strings() {
        let text = "T = { name = \"Zarek\", other = \"Ignored\", -- comment \"Nope\"\n x = [[Long \"Quoted\" text]], s = \"a \\\"quote\\\" in\", n = 'Single' }";
        let v = strings(text);
        assert_eq!(v.iter().find(|(s, _)| s == "Zarek").map(|(_, n)| *n), Some(true));
        assert_eq!(v.iter().find(|(s, _)| s == "Ignored").map(|(_, n)| *n), Some(false));
        assert!(v.iter().all(|(s, _)| s != "Nope" && !s.contains("Long")));
        assert!(v.iter().any(|(s, _)| s == "a \"quote\" in"));
        assert!(v.iter().any(|(s, _)| s == "Single"));
    }

    #[test]
    fn the_folder_walk_finds_account_and_character_files() {
        let root = crate::settings::data_dir().join("wow-root");
        let _ = std::fs::remove_dir_all(&root);
        let acc = root.join("_forever_").join("WTF").join("Account").join("123#1");
        std::fs::create_dir_all(acc.join("SavedVariables")).unwrap();
        std::fs::create_dir_all(acc.join("Realm").join("Toon").join("SavedVariables")).unwrap();
        std::fs::write(acc.join("SavedVariables").join("A.lua"), "X = { [\"Veyrith\"] = 1 }").unwrap();
        std::fs::write(acc.join("SavedVariables").join("A.lua.bak"), "X = { [\"Backup\"] = 1 }").unwrap();
        std::fs::write(acc.join("Realm").join("Toon").join("SavedVariables").join("B.lua"), "Y = { player = \"Veyrith-Realm\" }").unwrap();
        let files = saved_variables_files(&root);
        assert_eq!(files.len(), 2, "{files:?}");
        let h = harvest(&files);
        assert_eq!(h.files, 2);
        let c = h.candidates(&no_words);
        let get = |n: &str| c.iter().find(|x| x.name == n).cloned();
        assert_eq!(get("Toon"), Some(Candidate { name: "Toon".into(), count: 1, name_like: 1 }), "the character's own folder");
        assert_eq!(get("Realm").map(|c| c.name_like), Some(2), "its realm folder, and the player field");
        assert_eq!(get("Veyrith"), Some(Candidate { name: "Veyrith".into(), count: 1, name_like: 1 }), "the player field; A.lua's plain key is a setting");
        assert!(c.iter().all(|x| x.name != "Backup"), ".bak files are not read");
        let _ = std::fs::remove_dir_all(&root);
    }
}
