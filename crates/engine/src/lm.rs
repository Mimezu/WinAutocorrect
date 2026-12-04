//! The bigram language model, one per language: unigram counts per lexicon id and a flat hash
//! table of bigram counts, both from the pipeline's `unigrams_*.tsv` / `bigrams_*.tsv`.
//! Scoring is stupid back-off with a small absolute discount: P(w2|w1) = (c12 - 0.75)/c1 when the
//! bigram was seen, else 0.4 * P(w2). Not a true distribution, but the scorer only compares
//! candidates with each other. Pure parts (tested): build, lookup, back-off. Doc: docs/ENGINE.md §4.

use std::io;

use crate::data::{Bytes, Out, check_magic, u32_at, u64_at};

/// The pseudo word id for a sentence start (`<s>` in the bigram files).
pub const SENT_START: u32 = u32::MAX - 1;
/// The pseudo word id for any number (`<num>` in the bigram files).
pub const NUM: u32 = u32::MAX - 2;

const LM_MAGIC: &[u8; 8] = b"WACBGLM1";
const LM_VERSION: u32 = 1;
const SLOT: usize = 12;
const HDR: usize = 12 + 8 + 4 + 8 + 8 + 8; // total, n, start_count, num_count, cap

#[inline]
fn key(w1: u32, w2: u32) -> u64 {
    (((w1 as u64) << 32) | w2 as u64).wrapping_add(1)
}

#[inline]
fn mix(k: u64) -> u64 {
    let mut z = k.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Builder for one language.
pub struct LmBuilder {
    n: usize,
    uni: Vec<u32>,
    total: u64,
    start_count: u64,
    num_count: u64,
    bigrams: Vec<(u64, u32)>,
}

impl LmBuilder {
    /// `n` is the lexicon size (unigram counts are indexed by lexicon id).
    pub fn new(n: usize) -> LmBuilder {
        LmBuilder { n, uni: vec![0; n], total: 0, start_count: 0, num_count: 0, bigrams: Vec::new() }
    }

    pub fn set_total(&mut self, total: u64) {
        self.total = total;
    }

    pub fn add_unigram(&mut self, id: u32, count: u32) {
        if id == NUM {
            self.num_count += count as u64;
        } else if (id as usize) < self.n {
            self.uni[id as usize] = self.uni[id as usize].saturating_add(count);
        }
    }

    pub fn add_bigram(&mut self, w1: u32, w2: u32, count: u32) {
        if w1 == SENT_START {
            self.start_count += count as u64;
        }
        self.bigrams.push((key(w1, w2), count));
    }

    pub fn bigram_count(&self) -> usize {
        self.bigrams.len()
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.bigrams.sort_unstable();
        // (merge duplicates: the pipeline should not emit them, but a sum is the right answer)
        let mut merged: Vec<(u64, u32)> = Vec::with_capacity(self.bigrams.len());
        for (k, c) in self.bigrams {
            if let Some(last) = merged.last_mut()
                && last.0 == k
            {
                last.1 = last.1.saturating_add(c);
            } else {
                merged.push((k, c));
            }
        }
        let mut cap: u64 = 16;
        while (cap as f32 * 0.7) < merged.len() as f32 {
            cap *= 2;
        }
        let mut slots = vec![0u8; cap as usize * SLOT];
        for (k, c) in &merged {
            let mut pos = (mix(*k) & (cap - 1)) as usize;
            loop {
                let off = pos * SLOT;
                if u64_at(&slots, off) == 0 {
                    slots[off..off + 8].copy_from_slice(&k.to_le_bytes());
                    slots[off + 8..off + 12].copy_from_slice(&c.to_le_bytes());
                    break;
                }
                pos = (pos + 1) & (cap as usize - 1);
            }
        }
        let mut out = Out::default();
        out.magic(LM_MAGIC, LM_VERSION);
        out.u64(self.total);
        out.u32(self.n as u32);
        out.u64(self.start_count);
        out.u64(self.num_count);
        out.u64(cap);
        for c in &self.uni {
            out.u32(*c);
        }
        out.bytes(&slots);
        out.0
    }
}

/// The read side for one language.
pub struct BigramLm {
    bytes: Bytes,
    n: usize,
    total: u64,
    start_count: u64,
    num_count: u64,
    cap: u64,
    o_slots: usize,
}

impl BigramLm {
    pub fn open(bytes: Bytes, what: &str) -> io::Result<BigramLm> {
        check_magic(&bytes, LM_MAGIC, LM_VERSION, what)?;
        let total = u64_at(&bytes, 12);
        let n = u32_at(&bytes, 20) as usize;
        let start_count = u64_at(&bytes, 24);
        let num_count = u64_at(&bytes, 32);
        let cap = u64_at(&bytes, 40);
        let o_slots = HDR + 4 * n;
        if !cap.is_power_of_two() || bytes.len() < o_slots + cap as usize * SLOT {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{what}: truncated")));
        }
        Ok(BigramLm { bytes, n, total, start_count, num_count, cap, o_slots })
    }

    /// An empty model (no counts): every lookup backs off to the lexicon frequency.
    pub fn empty(n: usize) -> BigramLm {
        BigramLm::open(Bytes::Owned(LmBuilder::new(n).finish()), "empty").expect("an empty model always opens")
    }

    pub fn size_bytes(&self) -> usize {
        self.bytes.len()
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    /// Count of a word as a bigram left side (`SENT_START` gives the sentence count).
    #[inline]
    pub fn uni_count(&self, id: u32) -> u64 {
        if id == SENT_START {
            return self.start_count;
        }
        if id == NUM {
            return self.num_count;
        }
        if (id as usize) < self.n { u32_at(&self.bytes, HDR + 4 * id as usize) as u64 } else { 0 }
    }

    #[inline]
    pub fn bigram_count(&self, w1: u32, w2: u32) -> u32 {
        let k = key(w1, w2);
        let b: &[u8] = &self.bytes;
        let mask = (self.cap - 1) as usize;
        let mut pos = (mix(k) as usize) & mask;
        loop {
            let off = self.o_slots + pos * SLOT;
            let kk = u64_at(b, off);
            if kk == 0 {
                return 0;
            }
            if kk == k {
                return u32_at(b, off + 8);
            }
            pos = (pos + 1) & mask;
        }
    }

    /// True when the bigram (w1, w2) was seen in the corpus.
    pub fn attested(&self, w1: u32, w2: u32) -> bool {
        self.bigram_count(w1, w2) > 0
    }

    /// ln P(w2 | w1) with `p_uni` = the unigram probability of w2 (from the lexicon frequency)
    /// and `log_backoff` the back-off weight. `prev = None` means no usable left context.
    #[inline]
    pub fn logp(&self, w2: u32, prev: Option<u32>, p_uni: f32, log_backoff: f32) -> f32 {
        let lp_uni = p_uni.max(1e-12).ln();
        let Some(w1) = prev else { return lp_uni };
        let c1 = self.uni_count(w1);
        if c1 == 0 {
            return lp_uni;
        }
        let c12 = self.bigram_count(w1, w2);
        if c12 > 0 {
            let p = ((c12 as f32 - 0.75).max(0.25)) / c1 as f32;
            p.ln().max(log_backoff + lp_uni)
        } else {
            log_backoff + lp_uni
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bigrams_raise_the_probability_and_unseen_pairs_back_off() {
        let mut b = LmBuilder::new(10);
        b.set_total(1000);
        b.add_unigram(1, 100); // "the"
        b.add_unigram(2, 50); // "quick"
        b.add_bigram(1, 2, 20);
        b.add_bigram(SENT_START, 1, 30);
        let lm = BigramLm::open(Bytes::Owned(b.finish()), "test").unwrap();
        assert_eq!(lm.bigram_count(1, 2), 20);
        assert_eq!(lm.bigram_count(2, 1), 0);
        assert_eq!(lm.uni_count(1), 100);
        assert_eq!(lm.uni_count(SENT_START), 30);
        assert!(lm.attested(SENT_START, 1));
        let seen = lm.logp(2, Some(1), 50e-6, -0.92);
        let unseen = lm.logp(2, Some(3), 50e-6, -0.92);
        let none = lm.logp(2, None, 50e-6, -0.92);
        assert!(seen > unseen, "{seen} > {unseen}");
        assert!((none - (50e-6f32).ln()).abs() < 1e-5);
        // w1 known, bigram unseen: backoff weight applied
        b_unseen(&lm);
    }

    fn b_unseen(lm: &BigramLm) {
        let v = lm.logp(5, Some(1), 50e-6, -0.92);
        assert!((v - ((50e-6f32).ln() - 0.92)).abs() < 1e-5);
    }

    #[test]
    fn an_empty_model_is_pure_unigram() {
        let lm = BigramLm::empty(5);
        assert_eq!(lm.bigram_count(1, 2), 0);
        assert!((lm.logp(1, Some(2), 1e-4, -0.92) - (1e-4f32).ln()).abs() < 1e-5);
    }
}
