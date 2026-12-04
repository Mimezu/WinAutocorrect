//! Word statistics over text we never keep: counts, unique counts and the engine-style hash set.
//! Nothing here returns or stores a word.

use std::collections::HashSet;
use std::time::Instant;

/// What the context thread would publish about a block of visible text.
#[derive(Debug, Clone, Default)]
pub struct WordStats {
    /// UTF-16 code units in the text (what UIA returned).
    pub chars: usize,
    /// Words (runs of letters/digits, apostrophes and hyphens allowed inside).
    pub words: usize,
    /// Distinct words, case-folded.
    pub unique: usize,
    /// Time to split + case-fold + hash every word into a `HashSet<u64>`.
    pub hash_us: f64,
}

/// FNV-1a 64 over the UTF-8 bytes of a case-folded word: the engine's "window words" key.
pub fn word_hash(word: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in word.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

fn is_joiner(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '-')
}

/// Split `text` into words, hash each into `set`, return the word count. The words themselves
/// live only in the iterator.
pub fn hash_words(text: &str, set: &mut HashSet<u64>) -> usize {
    let mut count = 0;
    let mut buf = String::with_capacity(32);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if !is_word_char(c) {
            continue;
        }
        buf.clear();
        buf.extend(c.to_lowercase());
        while let Some(&n) = chars.peek() {
            if is_word_char(n) {
                buf.extend(n.to_lowercase());
                chars.next();
            } else if is_joiner(n) {
                // a joiner counts only between two word characters
                let mut look = chars.clone();
                look.next();
                match look.peek() {
                    Some(&after) if is_word_char(after) => {
                        buf.push(n);
                        chars.next();
                    }
                    _ => break,
                }
            } else {
                break;
            }
        }
        count += 1;
        set.insert(word_hash(&buf));
    }
    count
}

/// Statistics over `text` (UTF-16 as UIA gave it). The text is dropped by the caller.
pub fn stats_utf16(text: &[u16]) -> WordStats {
    let s = String::from_utf16_lossy(text);
    let t0 = Instant::now();
    let mut set = HashSet::with_capacity(256);
    let words = hash_words(&s, &mut set);
    let hash_us = t0.elapsed().as_secs_f64() * 1e6;
    WordStats { chars: text.len(), words, unique: set.len(), hash_us }
}

/// Merge several blocks (visible ranges) into one set of statistics.
pub fn stats_blocks(blocks: &[Vec<u16>]) -> WordStats {
    let t0 = Instant::now();
    let mut set = HashSet::with_capacity(512);
    let mut words = 0;
    let mut chars = 0;
    for b in blocks {
        chars += b.len();
        let s = String::from_utf16_lossy(b);
        words += hash_words(&s, &mut set);
    }
    let hash_us = t0.elapsed().as_secs_f64() * 1e6;
    WordStats { chars, words, unique: set.len(), hash_us }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_folds() {
        let mut set = HashSet::new();
        let n = hash_words("Hello, hello! It's l'école -- re-read 42.", &mut set);
        assert_eq!(n, 6);
        assert_eq!(set.len(), 5); // hello, it's, l'école, re-read, 42
    }
}
