//! What people type in chat on purpose: abbreviations and slang typed lower-case (idk, tbh,
//! thx, lowkey, ngl) and letters stretched for emphasis (sooo, yesss, hmmm, pleaseee). Left as
//! typed: never respelled (thx -> the, yeet -> yet, sooo -> so) and never given capitals
//! (imo -> IMO: chat writes them lower-case). Typed with capitals they are left too.
//! Pure parts (tested): `is_chat_word`, `stretch`. Doc: docs/ENGINE.md §2.

/// Chat abbreviations and slang, and developer words typed in chat (npm, repo, config),
/// lower-case, sorted (binary search).
const CHAT: &[&str] = &[
    "abt", "afaik", "afk", "ahh", "ama", "args", "asap", "async", "atm", "auth", "aww", "backend", "bae", "bc", "bday", "bestie", "besties", "bf", "bff", "bffs", "bpm", "brb", "bro", "bros", "brr", "bruh", "bts", "btw", "cli", "cmon", "codebase", "config", "configs", "convo", "convos", "crossplay", "cus", "cuz", "cya", "dedupe", "deets", "dev", "devs", "dm", "dms", "downvote", "dunno", "env", "envs", "eod", "eta", "fam", "faq", "fav", "fave", "faves", "favs", "fb", "fomo", "fr", "frfr", "frontend", "ftw", "fwiw", "fyi", "gf", "gg", "gl", "gm", "gn", "gonna", "gotta", "gtg", "hbd", "hbu", "highkey", "hm", "hmm", "hmu", "hr", "hrs", "icymi", "idc", "idek", "idgaf", "idk", "iirc", "ik", "ikr", "ily", "ima", "imho", "imma", "imo", "impl", "init", "insta", "inv", "invs", "irl", "istg", "jira", "jk", "jsyk", "jungler", "kk", "kubectl", "linter", "lmao", "lmfao", "lmk", "localhost", "lol", "lols", "lowkey", "mhm", "mm", "mmm", "msg", "msgs", "nbd", "nerfed", "newb", "nginx", "ngl", "noob", "noobs", "np", "npm", "nsfw", "nvm", "nw", "obv", "obvs", "ofc", "omg", "omw", "ooh", "ootd", "otoh", "params", "pls", "plz", "pnpm", "pov", "ppl", "prod", "redeploy", "regex", "repo", "repos", "rn", "rofl", "sesh", "shh", "sis", "smh", "smth", "speedrun", "sprint", "src", "srsly", "sry", "standup", "subreddit", "sudo", "sus", "tbf", "tbh", "tbt", "thnx", "tho", "thru", "thx", "tl;dr", "tldr", "tmi", "tmr", "tmrw", "todo", "todos", "ttyl", "txt", "txts", "ty", "tysm", "uh", "uhh", "um", "umm", "upvote", "upvotes", "ur", "util", "utils", "vid", "vids", "w/", "w/o", "wanna", "wbu", "welp", "wfh", "whatcha", "wtf", "wtv", "wyd", "yall", "yeet", "yolo", "yw", "zzz",
];

/// A chat abbreviation or slang word (lower-case input).
pub fn is_chat_word(lower: &str) -> bool {
    CHAT.binary_search(&lower).is_ok()
}

/// The words people write with the final g dropped, as speech (`goin`, `nothin`, `talkin`):
/// the forms that occur in the web corpus, and the common ones of chat. Any other `-in` word is
/// an ordinary slip (`encouragin`, `financin`: the g was meant).
const G_DROPPED: &[&str] = &[
    "anythin", "ballin", "bein", "bitchin", "buggin", "callin", "chillin", "comin", "cookin",
    "crushin", "cryin", "cuttin", "dancin", "doin", "dreamin", "drinkin", "drivin", "dyin",
    "eatin", "evenin", "feelin", "fishin", "flexin", "freakin", "frickin", "friggin", "fuckin",
    "gettin", "goin", "grindin", "hangin", "hatin", "havin", "hittin", "huntin", "jumpin",
    "kiddin", "livin", "lookin", "lovin", "lyin", "makin", "messin", "missin", "mornin", "nothin",
    "nuthin", "playin", "puttin", "rappin", "ridin", "rockin", "rollin", "runnin", "sayin",
    "shakin", "shootin", "singin", "sittin", "sleepin", "smokin", "somethin", "stayin", "takin",
    "talkin", "thinkin", "trippin", "tryin", "vibin", "waitin", "walkin", "wishin", "workin",
];

/// A word with its final g dropped in speech: `somethin`, `goin`, `nothin`.
pub fn g_dropped(lower: &str) -> bool {
    G_DROPPED.binary_search(&lower).is_ok()
}

/// What a stretched word is. A word stretched for emphasis shortens to a word or a chat word:
/// a run of four or more of one letter (`soooo`, `hmmmm`), or of three where the doubled form
/// is no better than the single one (`sooo`, `pleaseee`, `gooo`, `lolll`). Three of a letter is
/// a slip of one too many when the doubled form is the word (`willl`, `seeeing`); when both
/// forms are words, a tripled consonant is a slip (`alll`, `offf`, `commme`) unless people
/// stretch that letter on purpose (yesss, brrr), and a tripled vowel is a slip only when the
/// doubled form is the more common word (`goood`). A run that shortens to no word at all is an
/// ordinary typo for the rest of the pipeline (`acccodrs`, `runnnig`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stretch {
    None,
    Emphasis,
    Slip,
}

/// Letters stretched on purpose when tripled.
const STRETCHY: &[char] = &['h', 'r', 's', 'w', 'y', 'z'];

/// Classify the runs of `lower`; `fpm` gives a lower-case form's frequency per million (None:
/// not a word).
pub fn stretch(lower: &[char], fpm: &dyn Fn(&str) -> Option<f32>) -> Stretch {
    let mut i = 0;
    let mut out = Stretch::None;
    while i < lower.len() {
        let c = lower[i];
        let mut j = i;
        while j < lower.len() && lower[j] == c {
            j += 1;
        }
        let run = j - i;
        if c.is_alphabetic() && run >= 3 {
            let with = |k: usize| -> String { lower[..i].iter().chain(std::iter::repeat_n(&c, k)).chain(lower[j..].iter()).collect() };
            let (one_form, two_form) = (with(1), with(2));
            let (one, two) = (fpm(&one_form), fpm(&two_form));
            let emphasis = is_chat_word(&one_form)
                || is_chat_word(&two_form)
                || match (one, two) {
                    (None, None) => false,
                    (Some(_), None) => true,
                    _ if run >= 4 => one.is_some(),
                    (None, Some(_)) => false,
                    (Some(f1), Some(f2)) if "aeiou".contains(c) => f2 <= f1,
                    (Some(_), Some(_)) => STRETCHY.contains(&c),
                };
            if emphasis {
                return Stretch::Emphasis;
            }
            if run == 3 && two.is_some() {
                out = Stretch::Slip;
            }
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_g_is_speech() {
        assert!(g_dropped("somethin") && g_dropped("goin") && g_dropped("nuthin"));
        assert!(!g_dropped("begi") && !g_dropped("cabin"));
        assert!(G_DROPPED.windows(2).all(|w| w[0] < w[1]), "sorted");
        // (a rare -in form is a slip: the g was meant)
        assert!(!g_dropped("encouragin") && !g_dropped("financin"));
    }

    #[test]
    fn the_list_is_sorted_and_found() {
        assert!(CHAT.windows(2).all(|w| w[0] < w[1]), "CHAT must stay sorted for the binary search");
        assert!(is_chat_word("idk") && is_chat_word("thx") && !is_chat_word("the"));
    }

    #[test]
    fn a_stretched_word_is_emphasis_and_one_letter_too_many_a_slip() {
        let words = [("so", 2000.0), ("yes", 300.0), ("please", 200.0), ("will", 2000.0), ("hm", 5.0), ("hmm", 10.0), ("all", 3000.0), ("al", 20.0), ("too", 800.0), ("to", 25000.0), ("off", 400.0), ("of", 30000.0), ("good", 900.0), ("god", 300.0), ("go", 1000.0), ("goo", 3.0), ("seeing", 80.0), ("lol", 50.0), ("loll", 0.5), ("come", 600.0), ("comme", 900.0)];
        let fpm = |w: &str| words.iter().find(|(x, _)| *x == w).map(|(_, f)| *f as f32);
        let s = |w: &str| stretch(&w.chars().collect::<Vec<_>>(), &fpm);
        assert_eq!(s("sooo"), Stretch::Emphasis);
        assert_eq!(s("soooo"), Stretch::Emphasis);
        assert_eq!(s("yesss"), Stretch::Emphasis);
        assert_eq!(s("pleaseee"), Stretch::Emphasis);
        assert_eq!(s("hmmm"), Stretch::Emphasis, "a chat word");
        assert_eq!(s("commme"), Stretch::Slip, "come and comme: m is no letter stretched on purpose");
        assert_eq!(s("runnnig"), Stretch::None, "no word either way: an ordinary typo");
        assert_eq!(s("asssassans"), Stretch::None);
        assert_eq!(s("tooo"), Stretch::Emphasis, "to is the more common: too stretched");
        assert_eq!(s("gooo"), Stretch::Emphasis);
        assert_eq!(s("lolll"), Stretch::Emphasis, "a chat word stretched");
        assert_eq!(s("willl"), Stretch::Slip);
        assert_eq!(s("alll"), Stretch::Slip);
        assert_eq!(s("offf"), Stretch::Slip);
        assert_eq!(s("goood"), Stretch::Slip);
        assert_eq!(s("seeeing"), Stretch::Slip);
        assert_eq!(s("will"), Stretch::None);
    }
}
