//! The set of binary artifacts the engine runs on, how `build-data` makes them from the
//! pipeline's TSV files (docs/M1-DATA-CONTRACT.md), and how the engine maps them at start.
//! Files in `data/build/bin/`: lexicon.fst, lexicon.side, symspell.idx, accent.idx,
//! lm_en.bin, lm_fr.bin, lid.bin. Load is a handful of mmaps and header checks: milliseconds.
//! Pure parts (tested): build from TSV text + load, through the fixtures. Doc: docs/ENGINE.md §7.

use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::accent::{AccentBuilder, AccentIndex};
use crate::data::{Bytes, write_atomic};
use crate::lexicon::{LANG_EN, LANG_FR, Lexicon, LexiconBuilder, Row, parse_flags};
use crate::lid::{CharLid, LidBuilder};
use crate::data::{HashIndex, HashIndexBuilder};
use crate::lexicon::FLAG_NOSUGGEST;
use crate::lm::{BigramLm, LmBuilder, NUM, SENT_START};
use crate::token::hash_chars;
use crate::symspell::{SymSpell, SymSpellBuilder};

/// Everything read-only the engine needs.
pub struct DataSet {
    pub lexicon: Lexicon,
    pub symspell: SymSpell,
    pub accent: AccentIndex,
    pub lm_en: BigramLm,
    pub lm_fr: BigramLm,
    pub lid: CharLid,
    /// Hashes of words frequent in the n-gram corpus but missing from the lexicon: left alone.
    pub corpus: HashIndex,
}

pub const FILES: [&str; 8] = ["lexicon.fst", "lexicon.side", "symspell.idx", "accent.idx", "lm_en.bin", "lm_fr.bin", "lid.bin", "corpus.idx"];

impl DataSet {
    /// Map the artifacts in `dir`.
    pub fn load(dir: &Path) -> io::Result<DataSet> {
        let map = |name: &str| Bytes::map(&dir.join(name)).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dir.join(name).display())));
        Ok(DataSet {
            lexicon: Lexicon::open(map("lexicon.fst")?, map("lexicon.side")?)?,
            symspell: SymSpell::open(map("symspell.idx")?)?,
            accent: AccentIndex::open(map("accent.idx")?)?,
            lm_en: BigramLm::open(map("lm_en.bin")?, "lm_en.bin")?,
            lm_fr: BigramLm::open(map("lm_fr.bin")?, "lm_fr.bin")?,
            lid: CharLid::open(map("lid.bin")?)?,
            corpus: HashIndex::open(map("corpus.idx")?, "corpus.idx")?,
        })
    }

    /// Bytes mapped or held, per artifact.
    pub fn size_bytes(&self) -> usize {
        self.lexicon.size_bytes() + self.symspell.size_bytes() + self.accent.size_bytes() + self.lm_en.size_bytes() + self.lm_fr.size_bytes() + self.lid.size_bytes() + self.corpus.size_bytes()
    }
}

/// Knobs of the build.
#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// Forms at or above this frequency (per million) are indexed at distance 2; the rest at 1.
    pub d2_min_fpm: f32,
    /// Forms at or above this frequency are indexed at all in SymSpell (0 = all).
    pub index_min_fpm: f32,
    /// Corpus words missing from the lexicon at or above this corpus frequency (per million) are protected.
    pub corpus_min_fpm: f32,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions { d2_min_fpm: 0.5, index_min_fpm: 0.05, corpus_min_fpm: 3.0 }
    }
}

/// What the build produced.
#[derive(Clone, Debug, Default)]
pub struct BuildReport {
    pub lexicon_entries: usize,
    pub symspell_entries: usize,
    pub accent_entries: usize,
    pub bigrams_en: usize,
    pub bigrams_fr: usize,
    pub skipped_bigram_rows: usize,
    pub corpus_words: usize,
    pub files: Vec<(String, u64)>,
    pub seconds: f32,
}

fn open(path: &Path) -> io::Result<BufReader<std::fs::File>> {
    std::fs::File::open(path).map(BufReader::new).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

/// Build every artifact from the TSVs in `tsv_dir` into `out_dir`.
pub fn build(tsv_dir: &Path, out_dir: &Path, opts: &BuildOptions) -> io::Result<BuildReport> {
    let t0 = Instant::now();
    std::fs::create_dir_all(out_dir)?;
    let mut report = BuildReport::default();

    // lexicon
    let mut lb = LexiconBuilder::default();
    let mut lines = open(&tsv_dir.join("lexicon.tsv"))?.lines();
    let _header = lines.next();
    for line in lines {
        let line = line?;
        let mut it = line.split('\t');
        let (Some(form), Some(lang), Some(fpm), flags) = (it.next(), it.next(), it.next(), it.next().unwrap_or("")) else { continue };
        if form.is_empty() || form.chars().count() > crate::token::MAX_WORD {
            continue;
        }
        let lang = match lang {
            "en" => LANG_EN,
            "fr" => LANG_FR,
            _ => continue,
        };
        let fpm: f32 = fpm.parse().unwrap_or(0.0);
        lb.add(&Row { form, lang, fpm, flags: parse_flags(flags) });
    }
    report.lexicon_entries = lb.len();
    let (fst_bytes, side_bytes) = lb.finish()?;
    let lexicon = Lexicon::open(Bytes::Owned(fst_bytes), Bytes::Owned(side_bytes))?;

    // accent skeletons of accented French words: a corpus word that is one of these is a typo
    // the corpus made ("ecole" for "école"), not a word to protect.
    let mut skeletons: std::collections::HashSet<u64> = std::collections::HashSet::new();
    for id in 0..lexicon.len() as u32 {
        let form = lexicon.form(id);
        let suggestable = lexicon.flags(id) & FLAG_NOSUGGEST == 0;
        if suggestable && lexicon.lang(id) & LANG_FR != 0
            && let Some(w) = crate::token::Chars::new(form)
        {
            let sk = w.skeleton();
            if sk != w {
                skeletons.insert(hash_chars(sk.as_slice()));
            }
        }
    }

    // language models first so SymSpell can see corpus unigram frequencies too
    let mut corpus = HashIndexBuilder::default();
    let (lm_en, n_en, sk_en) = build_lm(tsv_dir, "en", &lexicon, opts, &mut corpus, &skeletons)?;
    let (lm_fr, n_fr, sk_fr) = build_lm(tsv_dir, "fr", &lexicon, opts, &mut corpus, &skeletons)?;
    let lm_en_view = BigramLm::open(Bytes::Owned(lm_en.clone()), "lm_en.bin")?;
    let lm_fr_view = BigramLm::open(Bytes::Owned(lm_fr.clone()), "lm_fr.bin")?;
    report.bigrams_en = n_en;
    report.bigrams_fr = n_fr;
    report.skipped_bigram_rows = sk_en + sk_fr;
    report.corpus_words = corpus.len();

    // symspell, accent, lid: one pass over the lexicon
    let mut sb = SymSpellBuilder::default();
    let mut ab = AccentBuilder::default();
    let mut lid = LidBuilder::default();
    let en_total = lm_en_view.total().max(1) as f32;
    let fr_total = lm_fr_view.total().max(1) as f32;
    for id in 0..lexicon.len() as u32 {
        let form = lexicon.form(id);
        let en_uni_fpm = lm_en_view.uni_count(id) as f32 * 1e6 / en_total;
        let fr_uni_fpm = lm_fr_view.uni_count(id) as f32 * 1e6 / fr_total;
        let effective_fpm = lexicon.fpm(id).max(en_uni_fpm).max(fr_uni_fpm);
        let suggestable = lexicon.flags(id) & FLAG_NOSUGGEST == 0;
        if suggestable && effective_fpm >= opts.index_min_fpm {
            let max_d = if effective_fpm >= opts.d2_min_fpm { 2 } else { 1 };
            let weight = (effective_fpm * 100.0).min(u32::MAX as f32) as u32;
            sb.add_weighted(id, form, max_d, weight);
        }
        if suggestable && lexicon.lang(id) & LANG_FR != 0 {
            ab.add(id, form);
        }
        let w_en = if lexicon.fpm_en(id) > 0.0 { (1.0 + lexicon.fpm_en(id)).ln() } else { 0.1 };
        let w_fr = if lexicon.fpm_fr(id) > 0.0 { (1.0 + lexicon.fpm_fr(id)).ln() } else { 0.1 };
        if lexicon.lang(id) & LANG_EN != 0 {
            lid.add(form, LANG_EN, w_en);
        }
        if lexicon.lang(id) & LANG_FR != 0 {
            lid.add(form, LANG_FR, w_fr);
        }
    }
    report.symspell_entries = sb.entries();
    report.accent_entries = ab.entries();

    // write
    let outputs: [(&str, Vec<u8>); 8] = [
        ("lexicon.fst", lexicon_fst_bytes(&lexicon)),
        ("lexicon.side", lexicon_side_bytes(&lexicon)),
        ("symspell.idx", sb.finish()),
        ("accent.idx", ab.finish()),
        ("lm_en.bin", lm_en),
        ("lm_fr.bin", lm_fr),
        ("lid.bin", lid.finish()),
        ("corpus.idx", corpus.finish(0.75)),
    ];
    for (name, bytes) in outputs {
        write_atomic(&out_dir.join(name), &bytes)?;
        report.files.push((name.to_string(), bytes.len() as u64));
    }
    report.seconds = t0.elapsed().as_secs_f32();
    Ok(report)
}

fn lexicon_fst_bytes(lx: &Lexicon) -> Vec<u8> {
    // (the builder gave us the bytes already; re-reading them from the opened lexicon keeps one path)
    lx.fst_bytes().to_vec()
}

fn lexicon_side_bytes(lx: &Lexicon) -> Vec<u8> {
    lx.side_bytes().to_vec()
}

/// unigrams_<lang>.tsv + bigrams_<lang>.tsv -> model bytes, (bigram rows kept, rows skipped).
/// Frequent corpus words missing from the lexicon go into `corpus` (never corrected).
fn build_lm(tsv_dir: &Path, lang: &str, lexicon: &Lexicon, opts: &BuildOptions, corpus: &mut HashIndexBuilder, skeletons: &std::collections::HashSet<u64>) -> io::Result<(Vec<u8>, usize, usize)> {
    let mut lm = LmBuilder::new(lexicon.len());
    let uni_path = tsv_dir.join(format!("unigrams_{lang}.tsv"));
    let bi_path = tsv_dir.join(format!("bigrams_{lang}.tsv"));
    let mut kept = 0;
    let mut skipped = 0;
    if uni_path.exists() {
        let mut lines = open(&uni_path)?.lines();
        let _header = lines.next();
        let mut lower = String::new();
        let mut total = 0u64;
        for line in lines {
            let line = line?;
            let mut it = line.split('\t');
            let (Some(w), Some(c)) = (it.next(), it.next()) else { continue };
            let c: u64 = c.parse().unwrap_or(0);
            if w == "#total" {
                lm.set_total(c);
                total = c;
                continue;
            }
            if w == "<num>" {
                lm.add_unigram(NUM, c.min(u32::MAX as u64) as u32);
                continue;
            }
            if w == "<s>" {
                continue;
            }
            match id_of(lexicon, w, &mut lower) {
                Some(id) => lm.add_unigram(id, c.min(u32::MAX as u64) as u32),
                None => {
                    // (a word the corpus uses often but the dictionaries lack: a name, slang, a
                    // domain word. Correcting it would be wrong more often than right.)
                    let fpm = if total > 0 { c as f64 * 1e6 / total as f64 } else { 0.0 };
                    let chars: Vec<char> = lower.chars().collect();
                    let shape_ok = chars.len() >= 3 && chars.iter().all(|ch| ch.is_alphabetic() || *ch == '\'' || *ch == '-');
                    let unaccented_french = skeletons.contains(&hash_chars(&chars));
                    if fpm >= opts.corpus_min_fpm as f64 && shape_ok && !unaccented_french {
                        corpus.insert(hash_chars(&chars), 0);
                    }
                }
            }
        }
    }
    if bi_path.exists() {
        let mut lines = open(&bi_path)?.lines();
        let _header = lines.next();
        let mut lower = String::new();
        for line in lines {
            let line = line?;
            let mut it = line.split('\t');
            let (Some(w1), Some(w2), Some(c)) = (it.next(), it.next(), it.next()) else { continue };
            let c: u32 = c.parse().unwrap_or(0);
            let id1 = match w1 {
                "<s>" => Some(SENT_START),
                "<num>" => Some(NUM),
                _ => id_of(lexicon, w1, &mut lower),
            };
            let id2 = if w2 == "<num>" { None } else { id_of(lexicon, w2, &mut lower) };
            match (id1, id2) {
                (Some(a), Some(b)) if c > 0 => {
                    lm.add_bigram(a, b, c);
                    kept += 1;
                }
                _ => skipped += 1,
            }
        }
    }
    Ok((lm.finish(), kept, skipped))
}

fn id_of(lexicon: &Lexicon, w: &str, lower: &mut String) -> Option<u32> {
    lower.clear();
    for ch in w.chars() {
        lower.push(crate::token::lower(ch));
    }
    lexicon.lookup_str(lower)
}

/// The default artifact folder relative to a project root.
pub fn default_bin_dir(root: &Path) -> PathBuf {
    root.join("data").join("build").join("bin")
}
