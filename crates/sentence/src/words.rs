//! Splits the text before the caret into words with byte spans, and says where sentences end.
//! A word is a run of non-space characters; its core is the part between the first and the last
//! letter or digit (the same rule the engine uses), so quotes, brackets and punctuation stay put.
//! Pure parts (tested): everything.

/// One whitespace-separated token of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Word {
    /// Byte span of the whole token (with its punctuation).
    pub start: usize,
    pub end: usize,
    /// Byte span of the core (first to last alphanumeric character); empty for pure punctuation.
    pub core_start: usize,
    pub core_end: usize,
    /// The token closes a sentence (`.`, `!`, `?`, `…` after the core) or a line.
    pub ends_sentence: bool,
}

impl Word {
    pub fn core<'a>(&self, text: &'a str) -> &'a str {
        &text[self.core_start..self.core_end]
    }

    pub fn token<'a>(&self, text: &'a str) -> &'a str {
        &text[self.start..self.end]
    }

    /// The token has punctuation after its core ("word," or "word.").
    pub fn has_trailing_punct(&self) -> bool {
        self.core_end < self.end
    }
}

/// Split `text` into words.
pub fn split(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut it = text.char_indices().peekable();
    while let Some(&(i, ch)) = it.peek() {
        if ch.is_whitespace() {
            if ch == '\n' && let Some(last) = out.last_mut() {
                let last: &mut Word = last;
                last.ends_sentence = true;
            }
            it.next();
            continue;
        }
        let start = i;
        let mut end = i;
        while let Some(&(j, c)) = it.peek() {
            if c.is_whitespace() {
                break;
            }
            end = j + c.len_utf8();
            it.next();
        }
        let tok = &text[start..end];
        let cs = tok.find(|c: char| c.is_alphanumeric()).unwrap_or(tok.len());
        let ce = tok.rfind(|c: char| c.is_alphanumeric()).map_or(cs, |k| k + tok[k..].chars().next().map_or(1, |c| c.len_utf8()));
        // (French puts a space before ? and !: a token of punctuation alone can end the sentence)
        let tail = if cs == tok.len() { tok } else { &tok[ce..] };
        let ends_sentence = tail.contains(['.', '!', '?', '…']);
        out.push(Word { start, end, core_start: start + cs, core_end: start + ce, ends_sentence });
    }
    out
}

/// Lowercase with the typographic apostrophe folded to `'` (the key the tables are written in).
pub fn fold(core: &str) -> String {
    core.chars().flat_map(|c| if c == '’' { '\''.to_lowercase() } else { c.to_lowercase() }).collect()
}

/// The shape of a word, as far as this crate cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// no capital at all
    Lower,
    /// one capital, the first letter
    Capitalised,
    /// anything else: ALL-CAPS, inner capitals
    Other,
}

pub fn shape(core: &str) -> Shape {
    let mut uppers = 0;
    let mut first_upper = false;
    for (i, c) in core.chars().filter(|c| c.is_alphabetic()).enumerate() {
        if c.is_uppercase() {
            uppers += 1;
            if i == 0 {
                first_upper = true;
            }
        }
    }
    match (uppers, first_upper) {
        (0, _) => Shape::Lower,
        (1, true) => Shape::Capitalised,
        _ => Shape::Other,
    }
}

/// Give `to` the capital of a capitalised `from` ("Their" typed, "there" chosen: "There"); a
/// replacement that carries its own capital ("I'm") keeps it. The typed apostrophe style is kept.
pub fn recase(from: &str, to: &str) -> String {
    let mut out = String::with_capacity(to.len() + 2);
    if shape(from) == Shape::Capitalised && shape(to) == Shape::Lower {
        let mut done = false;
        for c in to.chars() {
            if !done && c.is_alphabetic() {
                out.extend(c.to_uppercase());
                done = true;
            } else {
                out.push(c);
            }
        }
    } else {
        out.push_str(to);
    }
    if from.contains('’') { out.replace('\'', "’") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_keep_their_spans_and_cores() {
        let t = "It doesn't feel tha good, (really).\nNext one";
        let w = split(t);
        let cores: Vec<&str> = w.iter().map(|x| x.core(t)).collect();
        assert_eq!(cores, ["It", "doesn't", "feel", "tha", "good", "really", "Next", "one"]);
        assert_eq!(w[4].token(t), "good,");
        assert!(w[4].has_trailing_punct() && !w[4].ends_sentence);
        assert!(w[5].ends_sentence);
        assert!(!w[6].ends_sentence);
    }

    #[test]
    fn a_newline_closes_the_sentence_before_it() {
        let t = "no full stop\nnew line";
        let w = split(t);
        assert!(w[2].ends_sentence);
        assert!(!w[1].ends_sentence);
    }

    #[test]
    fn punctuation_alone_has_an_empty_core() {
        let t = "wait -- what ?";
        let w = split(t);
        assert_eq!(w[1].core(t), "");
        assert!(w[3].ends_sentence);
    }

    #[test]
    fn shapes() {
        assert_eq!(shape("their"), Shape::Lower);
        assert_eq!(shape("Their"), Shape::Capitalised);
        assert_eq!(shape("NASA"), Shape::Other);
        assert_eq!(shape("iPhone"), Shape::Other);
        assert_eq!(shape("l'École"), Shape::Other);
    }

    #[test]
    fn recase_follows_the_typed_capital_and_apostrophe() {
        assert_eq!(recase("Their", "there"), "There");
        assert_eq!(recase("their", "there"), "there");
        assert_eq!(recase("im", "I'm"), "I'm");
        assert_eq!(recase("Its", "it's"), "It's");
        assert_eq!(recase("it’s", "its"), "its");
        assert_eq!(recase("you’re", "you're"), "you’re");
        assert_eq!(fold("You’re"), "you're");
    }
}
