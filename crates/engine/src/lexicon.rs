//! The combined EN+FR lexicon: an `fst` map from the lowercase form to a word id, and side
//! arrays indexed by that id (language bits, per-language log frequency, flags, the form itself
//! for distance checks, and the dictionary casing of proper nouns). Everything is memory-mapped.
//! Rule: a form is "known" if it is in either language; the engine never changes a known word's
//! letters. Pure parts (tested): build from rows, lookup, flags, frequency round trip.
//! Doc: docs/ENGINE.md §2, §7.

use std::collections::BTreeMap;
use std::io;

use fst::{Map, MapBuilder};

use crate::data::{Bytes, Out, check_magic, u16_at, u32_at};
use crate::token::casing;

pub const LANG_EN: u8 = 1;
pub const LANG_FR: u8 = 2;

/// Flag bits per word.
pub const FLAG_PROPER: u8 = 1;
pub const FLAG_ABBR: u8 = 2;
pub const FLAG_FR_LOWER: u8 = 4;
pub const FLAG_US: u8 = 8;
pub const FLAG_GB: u8 = 16;
pub const FLAG_CA: u8 = 32;
/// The only dictionary spelling has a capital (Paris, Monday): the lowercase form is not a word of its own.
pub const FLAG_CASED: u8 = 64;
/// Valid, never offered as a correction (the dictionaries' NOSUGGEST words).
pub const FLAG_NOSUGGEST: u8 = 128;

const SIDE_MAGIC: &[u8; 8] = b"WACLEXS1";
const SIDE_VERSION: u32 = 1;

/// Frequency per million -> u16 (0 = absent), log scale: 1 unit = 1/2000 of a natural log.
pub fn encode_fpm(fpm: f32) -> u16 {
    if fpm <= 0.0 {
        return 0;
    }
    let v = ((fpm.max(1e-4).ln() + 10.0) * 2000.0).round();
    v.clamp(1.0, 65535.0) as u16
}

/// u16 -> frequency per million (0 -> 0).
pub fn decode_fpm(v: u16) -> f32 {
    if v == 0 { 0.0 } else { (v as f32 / 2000.0 - 10.0).exp() }
}

/// One row of lexicon.tsv.
#[derive(Clone, Debug)]
pub struct Row<'a> {
    pub form: &'a str,
    pub lang: u8,
    pub fpm: f32,
    pub flags: u8,
}

/// Parse the flags column ("proper,fr_lower").
pub fn parse_flags(s: &str) -> u8 {
    let mut f = 0;
    for part in s.split(',') {
        f |= match part.trim() {
            "proper" => FLAG_PROPER,
            "abbr" => FLAG_ABBR,
            "fr_lower" => FLAG_FR_LOWER,
            "us" => FLAG_US,
            "gb" => FLAG_GB,
            "ca" => FLAG_CA,
            "nosuggest" => FLAG_NOSUGGEST,
            _ => 0,
        };
    }
    f
}

#[derive(Default)]
struct Entry {
    lang: u8,
    fpm_en: f32,
    fpm_fr: f32,
    flags: u8,
    /// a lowercase row exists (so the word is a common word in some reading)
    has_lower: bool,
    /// NOSUGGEST from a capitalised row only ("To", a French proper noun): it must not block the
    /// common lowercase word ("to") when one exists
    cased_nosuggest: bool,
    /// the first capitalised dictionary spelling seen
    cased: Option<String>,
}

/// Collects rows and writes the two files.
#[derive(Default)]
pub struct LexiconBuilder {
    entries: BTreeMap<String, Entry>,
}

impl LexiconBuilder {
    pub fn add(&mut self, row: &Row) {
        let key: String = row.form.chars().map(crate::token::lower).collect();
        let e = self.entries.entry(key).or_default();
        e.lang |= row.lang;
        if row.lang & LANG_EN != 0 {
            e.fpm_en = e.fpm_en.max(row.fpm);
        }
        if row.lang & LANG_FR != 0 {
            e.fpm_fr = e.fpm_fr.max(row.fpm);
        }
        let shape: Vec<char> = row.form.chars().collect();
        let lower_row = casing(&shape) == crate::token::Casing::Lower;
        if lower_row || row.flags & FLAG_NOSUGGEST == 0 {
            e.flags |= row.flags & !FLAG_CASED;
        } else {
            e.flags |= row.flags & !(FLAG_CASED | FLAG_NOSUGGEST);
            e.cased_nosuggest = true;
        }
        if lower_row {
            e.has_lower = true;
        } else if e.cased.is_none() {
            e.cased = Some(row.form.to_string());
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Produce (fst bytes, side bytes).
    pub fn finish(self) -> io::Result<(Vec<u8>, Vec<u8>)> {
        let n = self.entries.len();
        let mut fst_b = MapBuilder::memory();
        let mut lang = Vec::with_capacity(n);
        let mut fen = Vec::with_capacity(n);
        let mut ffr = Vec::with_capacity(n);
        let mut flags = Vec::with_capacity(n);
        let mut form_off: Vec<u32> = Vec::with_capacity(n + 1);
        let mut form_blob: Vec<u8> = Vec::new();
        let mut cased: Vec<(u32, String)> = Vec::new();
        for (id, (key, e)) in self.entries.into_iter().enumerate() {
            fst_b.insert(key.as_bytes(), id as u64).map_err(|e| io::Error::other(e.to_string()))?;
            lang.push(e.lang);
            fen.push(encode_fpm(e.fpm_en));
            ffr.push(encode_fpm(e.fpm_fr));
            let mut f = e.flags;
            if e.cased_nosuggest && !e.has_lower {
                // (only capitalised spellings, all of them NOSUGGEST in some dictionary)
                f |= FLAG_NOSUGGEST;
            }
            if let Some(c) = e.cased
                && !e.has_lower
            {
                f |= FLAG_CASED;
                cased.push((id as u32, c));
            }
            flags.push(f);
            form_off.push(form_blob.len() as u32);
            form_blob.extend_from_slice(key.as_bytes());
        }
        form_off.push(form_blob.len() as u32);
        let fst_bytes = fst_b.into_inner().map_err(|e| io::Error::other(e.to_string()))?;

        let mut out = Out::default();
        out.magic(SIDE_MAGIC, SIDE_VERSION);
        out.u32(n as u32);
        out.u32(cased.len() as u32);
        out.u32(form_blob.len() as u32);
        let cased_blob_len: usize = cased.iter().map(|(_, s)| s.len()).sum();
        out.u32(cased_blob_len as u32);
        out.bytes(&lang);
        for v in &fen {
            out.u16(*v);
        }
        for v in &ffr {
            out.u16(*v);
        }
        out.bytes(&flags);
        for v in &form_off {
            out.u32(*v);
        }
        out.bytes(&form_blob);
        // cased table: (id, offset) pairs sorted by id, a sentinel pair with the end offset, then the blob
        let mut off = 0u32;
        for (id, s) in &cased {
            out.u32(*id);
            out.u32(off);
            off += s.len() as u32;
        }
        out.u32(u32::MAX);
        out.u32(off);
        for (_, s) in &cased {
            out.bytes(s.as_bytes());
        }
        Ok((fst_bytes, out.0))
    }
}

/// The read side.
pub struct Lexicon {
    map: Map<Bytes>,
    side: Bytes,
    n: usize,
    n_cased: usize,
    o_lang: usize,
    o_fen: usize,
    o_ffr: usize,
    o_flags: usize,
    o_form_off: usize,
    o_form_blob: usize,
    o_cased: usize,
    o_cased_blob: usize,
}

impl Lexicon {
    pub fn open(fst_bytes: Bytes, side: Bytes) -> io::Result<Lexicon> {
        let map = Map::new(fst_bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("lexicon.fst: {e}")))?;
        check_magic(&side, SIDE_MAGIC, SIDE_VERSION, "lexicon.side")?;
        let n = u32_at(&side, 12) as usize;
        let n_cased = u32_at(&side, 16) as usize;
        let blob_len = u32_at(&side, 20) as usize;
        let cased_blob_len = u32_at(&side, 24) as usize;
        let o_lang = 28usize;
        let o_fen = o_lang.checked_add(n).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: overflow"))?;
        let o_ffr = 2usize.checked_mul(n).and_then(|x| o_fen.checked_add(x)).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: overflow"))?;
        let o_flags = 2usize.checked_mul(n).and_then(|x| o_ffr.checked_add(x)).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: overflow"))?;
        let o_form_off = o_flags.checked_add(n).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: overflow"))?;
        let o_form_blob = n.checked_add(1).and_then(|x| x.checked_mul(4)).and_then(|x| o_form_off.checked_add(x)).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: overflow"))?;
        let o_cased = o_form_blob.checked_add(blob_len).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: overflow"))?;
        let o_cased_blob = n_cased.checked_add(1).and_then(|x| x.checked_mul(8)).and_then(|x| o_cased.checked_add(x)).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: overflow"))?;
        let end = o_cased_blob.checked_add(cased_blob_len).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: overflow"))?;
        if side.len() < end || map.len() != n {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "lexicon.side: size does not match lexicon.fst"));
        }
        Ok(Lexicon { map, side, n, n_cased, o_lang, o_fen, o_ffr, o_flags, o_form_off, o_form_blob, o_cased, o_cased_blob })
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    pub fn size_bytes(&self) -> usize {
        self.map.as_fst().as_bytes().len() + self.side.len()
    }

    /// The id of a lowercase form (UTF-8 bytes), if known.
    #[inline]
    pub fn lookup(&self, lower_utf8: &[u8]) -> Option<u32> {
        self.map.get(lower_utf8).map(|v| v as u32)
    }

    /// Lookup from a `&str` that is already lowercase.
    pub fn lookup_str(&self, lower: &str) -> Option<u32> {
        self.lookup(lower.as_bytes())
    }

    #[inline]
    pub fn lang(&self, id: u32) -> u8 {
        self.side[self.o_lang + id as usize]
    }

    #[inline]
    pub fn flags(&self, id: u32) -> u8 {
        self.side[self.o_flags + id as usize]
    }

    #[inline]
    pub fn fpm_en(&self, id: u32) -> f32 {
        decode_fpm(u16_at(&self.side, self.o_fen + 2 * id as usize))
    }

    #[inline]
    pub fn fpm_fr(&self, id: u32) -> f32 {
        decode_fpm(u16_at(&self.side, self.o_ffr + 2 * id as usize))
    }

    /// The larger of the two language frequencies.
    #[inline]
    pub fn fpm(&self, id: u32) -> f32 {
        self.fpm_en(id).max(self.fpm_fr(id))
    }

    /// Byte length of the lowercase form (O(1), no UTF-8 validation).
    #[inline]
    pub fn form_byte_len(&self, id: u32) -> usize {
        let s = u32_at(&self.side, self.o_form_off + 4 * id as usize) as usize;
        let e = u32_at(&self.side, self.o_form_off + 4 * (id as usize + 1)) as usize;
        e.saturating_sub(s)
    }

    /// The lowercase form.
    #[inline]
    pub fn form(&self, id: u32) -> &str {
        let s = u32_at(&self.side, self.o_form_off + 4 * id as usize) as usize;
        let e = u32_at(&self.side, self.o_form_off + 4 * (id as usize + 1)) as usize;
        if s > e || self.o_form_blob + e > self.side.len() {
            return "";
        }
        // (the builder wrote valid UTF-8; a corrupt file would have failed the size check)
        std::str::from_utf8(&self.side[self.o_form_blob + s..self.o_form_blob + e]).unwrap_or("")
    }

    /// The dictionary casing (Paris) of a word with `FLAG_CASED`.
    pub fn cased_form(&self, id: u32) -> Option<&str> {
        if self.flags(id) & FLAG_CASED == 0 {
            return None;
        }
        let (mut lo, mut hi) = (0usize, self.n_cased);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let mid_id = u32_at(&self.side, self.o_cased + 8 * mid);
            match mid_id.cmp(&id) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    let s = u32_at(&self.side, self.o_cased + 8 * mid + 4) as usize;
                    let e = u32_at(&self.side, self.o_cased + 8 * (mid + 1) + 4) as usize;
                    return std::str::from_utf8(&self.side[self.o_cased_blob + s..self.o_cased_blob + e]).ok();
                }
            }
        }
        None
    }

    /// Iterate over all (form, id) pairs in order (build time only).
    pub fn stream(&self) -> fst::map::Stream<'_> {
        self.map.stream()
    }

    /// The (form, id) pairs whose form starts with `lower_prefix`, in order.
    pub fn prefix_stream(&self, lower_prefix: &str) -> fst::map::Stream<'_> {
        let lo = lower_prefix.as_bytes().to_vec();
        let mut hi = lo.clone();
        // (UTF-8 never holds 0xFF, so the last byte can always go up by one)
        if let Some(b) = hi.last_mut() {
            *b += 1;
        }
        if lo.is_empty() {
            return self.map.stream();
        }
        fst::IntoStreamer::into_stream(self.map.range().ge(lo).lt(hi))
    }

    /// The raw fst bytes (build time: written to disk).
    pub fn fst_bytes(&self) -> &[u8] {
        self.map.as_fst().as_bytes()
    }

    /// The raw side-array bytes (build time: written to disk).
    pub fn side_bytes(&self) -> &[u8] {
        &self.side
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(rows: &[(&str, &str, f32, &str)]) -> Lexicon {
        let mut b = LexiconBuilder::default();
        for (form, lang, fpm, flags) in rows {
            let lang = if *lang == "en" { LANG_EN } else { LANG_FR };
            b.add(&Row { form, lang, fpm: *fpm, flags: parse_flags(flags) });
        }
        let (f, s) = b.finish().unwrap();
        Lexicon::open(Bytes::Owned(f), Bytes::Owned(s)).unwrap()
    }

    #[test]
    fn a_capitalised_nosuggest_spelling_does_not_block_the_common_word() {
        // the French dictionary's "To" (a proper noun, NOSUGGEST) once made "to" unsuggestable
        let lx = build(&[("to", "en", 26915.0, ""), ("To", "fr", 81.0, "proper,nosuggest"), ("Xyzzy", "fr", 1.0, "proper,nosuggest"), ("damn", "en", 30.0, "nosuggest")]);
        let to = lx.lookup_str("to").unwrap();
        assert_eq!(lx.flags(to) & FLAG_NOSUGGEST, 0, "to stays suggestable");
        let x = lx.lookup_str("xyzzy").unwrap();
        assert_eq!(lx.flags(x) & FLAG_NOSUGGEST, FLAG_NOSUGGEST, "only capitalised spellings: still NOSUGGEST");
        let d = lx.lookup_str("damn").unwrap();
        assert_eq!(lx.flags(d) & FLAG_NOSUGGEST, FLAG_NOSUGGEST, "a lowercase NOSUGGEST row keeps its flag");
    }

    #[test]
    fn words_in_both_languages_share_one_id_with_both_bits() {
        let lx = build(&[("chat", "en", 100.0, ""), ("chat", "fr", 80.0, ""), ("école", "fr", 50.0, ""), ("Paris", "fr", 140.2, "proper"), ("Paris", "en", 90.0, "proper"), ("lundi", "fr", 55.0, "fr_lower")]);
        let chat = lx.lookup_str("chat").unwrap();
        assert_eq!(lx.lang(chat), LANG_EN | LANG_FR);
        assert!((lx.fpm_en(chat) - 100.0).abs() < 0.2);
        assert!((lx.fpm_fr(chat) - 80.0).abs() < 0.2);
        let ecole = lx.lookup_str("école").unwrap();
        assert_eq!(lx.lang(ecole), LANG_FR);
        assert_eq!(lx.fpm_en(ecole), 0.0);
        assert_eq!(lx.form(ecole), "école");
        assert!(lx.lookup_str("ecole").is_none());
        let paris = lx.lookup_str("paris").unwrap();
        assert_eq!(lx.flags(paris) & FLAG_CASED, FLAG_CASED);
        assert_eq!(lx.flags(paris) & FLAG_PROPER, FLAG_PROPER);
        assert_eq!(lx.cased_form(paris), Some("Paris"));
        let lundi = lx.lookup_str("lundi").unwrap();
        assert_eq!(lx.flags(lundi) & FLAG_FR_LOWER, FLAG_FR_LOWER);
        assert_eq!(lx.cased_form(lundi), None);
        assert_eq!(lx.len(), 4);
    }

    #[test]
    fn a_lowercase_row_removes_the_cased_flag() {
        let lx = build(&[("Polish", "en", 10.0, "proper"), ("polish", "en", 20.0, "")]);
        let id = lx.lookup_str("polish").unwrap();
        assert_eq!(lx.flags(id) & FLAG_CASED, 0);
        assert_eq!(lx.cased_form(id), None);
    }

    #[test]
    fn several_cased_forms_are_found_by_binary_search() {
        let lx = build(&[("Zed", "en", 1.0, "proper"), ("Monday", "en", 60.0, "proper"), ("Paris", "fr", 140.0, "proper"), ("apple", "en", 50.0, ""), ("London", "en", 100.0, "proper")]);
        for w in ["Zed", "Monday", "Paris", "London"] {
            let id = lx.lookup_str(&w.to_lowercase()).unwrap();
            assert_eq!(lx.cased_form(id), Some(w));
        }
        assert_eq!(lx.cased_form(lx.lookup_str("apple").unwrap()), None);
    }

    #[test]
    fn frequencies_round_trip_within_a_tenth_of_a_percent() {
        for f in [0.0001, 0.01, 1.0, 55.0, 312.4, 50000.12, 999_999.0] {
            let back = decode_fpm(encode_fpm(f));
            assert!((back - f).abs() / f < 0.001, "{f} -> {back}");
        }
        assert_eq!(decode_fpm(encode_fpm(0.0)), 0.0);
    }
}
