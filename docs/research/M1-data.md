# M1 data pipeline: what was built

Date: 2026-12-03. Contract: `docs/M1-DATA-CONTRACT.md`. Pipeline: `tools/data/`, entry point `tools/data/build_all.py`.

## 1. Output

All files are UTF-8, NFC, tab-separated, header line, `\n` line ends, no quoting (checked by `build_all.py`).

| File | Size | Rows | Notes |
|---|---|---|---|
| `data/build/lexicon.tsv` | 12.1 MB | 647,620 | 173,871 `en` + 473,749 `fr` |
| `data/build/unigrams_en.tsv` | 695 KB | 66,664 | + `#total 6291136` |
| `data/build/unigrams_fr.tsv` | 820 KB | 73,395 | + `#total 6549148` |
| `data/build/bigrams_en.tsv` | 5.7 MB | 399,107 | count >= 2 |
| `data/build/bigrams_fr.tsv` | 5.4 MB | 363,501 | count >= 2 |
| `data/build/SOURCES.md` | 6 KB | | generated |
| `data/licenses/*.txt` | 8 files | | SCOWL, Grammalecte, Lexique383, wordfreq, Leipzig-Corpora + MPL-2.0, Apache-2.0, CC-BY-SA-4.0 texts |

Whole build: 34 s on one core, below-normal priority, well under 2.5 GB RAM. Raw downloads on disk: 384 MB after extraction (196 MB of archives).

`data/build/SOURCES.md` lists every source with URL, version, download date, license, SHA256 and what it fed. `data/build/build-report.md` / `.json` hold the full statistics of the last run (including the random-row samples below).

## 2. How to rebuild

```
py -3.12 -m venv tools\.venv
tools\.venv\Scripts\python.exe -m pip install wordfreq==3.1.1
tools\.venv\Scripts\python.exe -I tools\data\build_all.py        # ~35 s, single core, < 2.5 GB RAM
```

`-I` (isolated mode) is deliberate: the raw downloads are untrusted data, and isolated mode stops Python from importing anything that sits next to them. The scripts add their own folder to `sys.path`. The script lowers its own priority to BELOW_NORMAL and uses one core. Options: `--skip-lexicon`, `--skip-ngrams`.

Raw data goes in `data/raw/<source>/`, one subfolder per source, archives extracted into `extracted/` beneath them (`data/raw/scowl/` holds the three zips and one folder per variant). Expected layout and file names are in `tools/data/common.py`; the download URLs are in `tools/data/sources.py` and `SOURCES.md`. Downloading is manual (curl), on purpose: the sources are small and the hashes in `SOURCES.md` are the check.

Scripts:

| Script | Role |
|---|---|
| `common.py` | Paths, NFC, TSV writer (rejects tabs/newlines in fields), SHA256, priority |
| `hunspell_unmunch.py` | Pure-Python Hunspell affix expander: FLAG long/num/char, PFX/SFX with cross product, continuation flags (twofold suffixes, prefix-after-suffix, suffix-after-prefix), FULLSTRIP, NEEDAFFIX, FORBIDDENWORD, ONLYINCOMPOUND, NOSUGGEST, KEEPCASE, CIRCUMFIX. Compound rules are ignored |
| `build_lexicon.py` | `lexicon.tsv` |
| `fr_lower_list.py` | Hand list of lemmas for `fr_lower` (days, months, ~230 nationality/regional adjectives and language names) |
| `build_ngrams.py` | `unigrams_*.tsv`, `bigrams_*.tsv` |
| `sources.py` | Source manifest, `SOURCES.md`, `data/licenses/*.txt` |
| `build_all.py` | Runs everything, contract checks, `build-report.md` |

## 3. Sources and licenses

| Source | Version | License | Ship? |
|---|---|---|---|
| SCOWL size 70, as the official `hunspell-en_US-large`, `en_GB-large`, `en_CA-large` packages (en-wl/wordlist on GitHub) | 2026.02.25 | SCOWL permissive notice (MIT-like, Kevin Atkinson); affix file BSD (Geoff Kuenning) | **Ship** with `data/licenses/SCOWL.txt` |
| Grammalecte / Dicollecte « Dictionnaires orthographiques français », Hunspell « Toutes variantes » | 7.7 (2025-12-15) | **MPL-2.0, confirmed from `README_dict_fr.txt` inside the archive** (the research note could not verify it) | **Ship**; the data file keeps the MPL notice (`data/licenses/Grammalecte-fr-dictionary.txt`) |
| Lexique 3.83 (lexique.org) | 3.83 | CC BY-SA 4.0 (README and `CC.BY.SA.txt` in the zip) | **Ship** the derived frequencies, credited; ShareAlike applies to that column |
| wordfreq 3.1.1 (pip) | 3.1.1 | Code Apache-2.0; data CC BY-SA 4.0 with the credits in the package METADATA (copied to `data/licenses/wordfreq.txt`) | **Ship** the derived `fpm` column, credited |
| Leipzig Corpora Collection `eng_news_2024_300K`, `fra_news_2023_300K` | built 2025-01-18 / 2024-01-11 | Terms-of-usage page says CC BY for downloads but also carries a CC BY-NC sentence (research note). **Not re-verified today**: the page sits behind a JavaScript bot check and I did not try to bypass it | **Build-only** until a human reads the terms page. The derived counts are heavily transformed, but treat them as build-only for now |

Deviations from the plan, and why:

- **SCOWL**: the SCOWL source tarball of 2026.02.25 is not published on GitHub (only Hunspell and Aspell packages are), and SourceForge answers scripted downloads of the 2020.12.07 tarball with HTML/403 pages, so I used the three official Hunspell `-large` packages, whose README says they "correspond to SCOWL size 70". Consequence: no separate `english-abbreviations`/`proper-names` class files; `proper`/`abbr` come from the stem's casing (see §4).
- **Downloads total**: 196 MB of archives (Leipzig 88 + 80 MB, Lexique 27 MB, Grammalecte 1 MB, SCOWL 0.9 MB) plus the wordfreq wheel; no single file over 88 MB.

What can ship: `lexicon.tsv` (SCOWL + Grammalecte forms, wordfreq + Lexique frequencies, all permissive or CC BY-SA / MPL with notices). Build-only: `unigrams_*` / `bigrams_*` until the Leipzig terms are confirmed.

## 4. lexicon.tsv: how it is built

- **English forms**: the three `en_*-large.dic` files are expanded with `hunspell_unmunch.py`. Stems with digits (`0th`, `1th/c` compound parts) are dropped; compound rules are ignored. Forms are kept if they are letters with optional inner `'` or `-` (ASCII apostrophe; `’` is normalised to `'`). A form present in all three lists carries no variant flag; otherwise it carries the lists it belongs to (`colour` -> `gb,ca`, `color` -> `us,ca`, `organise` -> `gb`).
- **French forms**: `fr-toutesvariantes.dic` expanded the same way (`FLAG long`, 177 affix classes, 6,179 rules). Two classes of generated forms are skipped on purpose: elision prefixes (`l'`, `d'`, `qu'`, `jusqu'`, `n'` ... which would produce `l'école`-style forms; the tokeniser splits those, and the engine sees `l'` and `école` separately) and hyphenated clitic suffixes (`-je`, `-t-il`, ...; the engine treats `-` as a boundary). Hyphenated stems (`peut-être`, `Saint-Étienne`) and apostrophe stems (`aujourd'hui`, `quelqu'un`) are kept.
- **Casing**: the dictionary's own casing. Hunspell accepts `Français` as a capitalised variant of `français`; the lexicon only has `français`, and the engine's rule "never lower an existing capital" covers the noun.
- **`proper`**: form generated from a stem whose first letter is a capital and which is not all caps (`Paris`, `McDonald`, `O'Brien`). **`abbr`**: stem with >= 2 letters, all capitals (`ADN`, `NASA`, `USA`). Neither dictionary marks dot-less abbreviations such as `Mr`, `etc`, `env`; they are plain words here.
- **`fpm`**: wordfreq `large` list (per million) for both languages, case-insensitive lookup. For French, when wordfreq has nothing, the mean of Lexique's `freqfilms2` and `freqlivres` (summed over homograph rows) is used. `0` when neither knows the form.
- **`fr_lower`**: lowercase French forms whose lemma is in the hand list (7 days, 13 months incl. `aout`/`août`, ~230 nationality/regional adjectives and language names). Inflections come from Lexique rows whose `lemme` is the hand lemma and `cgram` starts with ADJ or NOM (so `français`, `française`, `françaises`, `lundis`...), plus regular endings for lemmas Lexique lacks; a form is flagged only if the Grammalecte lexicon contains it.
- **`nosuggest`**: every expanded form of a stem that carries the dictionary's NOSUGGEST flag (`!` in SCOWL, `--` in Grammalecte). It combines with the other flags (`proper,nosuggest`).
- Flag order is fixed: `proper,abbr,fr_lower,us,gb,ca,nosuggest`. Rows are sorted by `lang`, then `form` (code-point order).

## 5. N-grams: how they are built

Source: the `-sentences.txt` of each Leipzig sample (300,000 shuffled single news sentences per language). Per sentence: NFC, curly apostrophes -> `'`, lowercase, then

- a token is a run of letters with inner apostrophes (`don't`, `i'm`, `o'brien`, `aujourd'hui`, `quelqu'un`);
- French elisions `l' d' j' m' t' s' n' c' ç' qu' jusqu' lorsqu' puisqu' quoiqu'` are split off as their own token (`l'`, `école`), matching the lexicon;
- hyphens separate tokens in both languages without breaking the chain (`peut-être` -> `peut`, `être`; `a-t-il` -> `a`, `t`, `il`), because the engine treats `-` as a boundary;
- anything containing a digit becomes `<num>` (consecutive numbers collapse to one), so `payé 5 euros` yields `<num> euros` rather than a false `payé euros`;
- `<s>` starts every sentence; any other punctuation breaks the bigram chain (no bigram across `,` `;` `:` quotes, dashes, brackets);
- tokens longer than 40 characters are treated as breaks.

Rows with count < 2 are dropped from both unigrams and bigrams. `#total N` (second line of the unigram files, right after the header) is the number of tokens **before** pruning, `<s>` included, so unigram probabilities stay consistent; `<s>` has its own unigram row (= number of sentences) for `P(w | <s>)`.

## 6. Counts and sanity checks

**Lexicon, English** (173,871 forms):

| List | Stems (no digits) | Forms after expansion |
|---|---|---|
| en_US-large | 76,935 | 172,921 |
| en_GB-large | 77,975 | 176,109 |
| en_CA-large | 77,200 | 173,306 |

- 165,671 forms are in all three lists (no variant flag); `us` 2,540, `gb` 5,655, `ca` 2,926 (a form can carry two, e.g. `colour gb,ca`).
- `proper` 27,859; `abbr` 1,349 (all-caps stems such as `NASA`, plus the hand list: `Mr`, `Dr`, `etc`, `Jan`...).
- `fpm` > 0 for 111,218 forms (64 %). The rest are rare inflections and proper nouns wordfreq's large list (800 frequency bins down to 1e-9) does not contain.
- `nosuggest` 69 forms from the 31 NOSUGGEST stems (SCOWL's taboo list; 3 of them `us`, 3 `gb,ca`, 2 `proper`).

**Lexicon, French** (473,749 forms from 87,004 stems):

- `proper` 9,796; `abbr` 1,085; `fr_lower` 834 (256 hand lemmas; 27 of them are unknown to Lexique and got regular inflections, all listed in `build-report.md`).
- `fpm` > 0 for 158,320 forms (33 %); 26,875 of those come from Lexique (wordfreq had nothing). The low share is expected: the Grammalecte expansion contains every verb form (`préavisasses`, `mannequinassent`) and most never occur in a corpus.
- `nosuggest` 1,340 forms from 550 NOSUGGEST stems. Grammalecte uses the flag more widely than SCOWL: besides slurs it marks unit symbols (`µWh`, `GBq`, `pPa`), roman numerals (`II`, `IVe`, `IIᵉ`) and currency codes (`EUR`, `CHF`, `CAD`), hence 445 `proper,nosuggest` and 87 `abbr,nosuggest` rows. For the engine this is still the right reading: known, never offered.
- 14 elision tokens (`l'`, `d'`, `qu'`, `jusqu'`, ...) were added so the lexicon vocabulary matches the n-gram tokeniser; `fpm` for them comes from Lexique (`l'` 13,563, `d'` 9,551, `n'` 7,473 ...) or from wordfreq's apostrophe-less token (`qu'` 5,754). `jusqu'`/`lorsqu'`/`puisqu'`/`quoiqu'` are under-counted there (9.3, 1.2, 0.5, 0.05) because wordfreq keeps `jusqu'à` as one token; the Leipzig unigrams give the realistic order (`jusqu'` 3,613 in 6.5 M tokens, i.e. ~550 per million).
- Single-letter French forms take Lexique's frequency, not wordfreq's: wordfreq strips the apostrophe of elisions, so its `l` (18,197 per million) is really `l'`. With wordfreq, a typo like `le` -> `l` would have outscored `la`.

**Both languages:** 20,863 forms exist in both lists (case-insensitive), e.g. `chat`, `pain`, `a`, `mars`, `organise`, `etc`. Spot checks: `the en 53703.2`, `été fr 1659.6`, `Paris fr 512.9 proper`, `lundi fr 81.28 fr_lower`, `colour en 30.9 gb,ca`, `color en 81.28 us,ca`, `organise en 3.16 gb`, `français fr 602.6 fr_lower`, `août fr 138 fr_lower`, `aout fr 5.25 fr_lower`, `ADN fr 13.8 abbr`, `Mr en 489.8 abbr`, `don't en 1584.9`, `aujourd'hui fr 416.9`, `peut-être fr 802.8`.

**Share of wordfreq's 50,000 most frequent words missing from the lexicon** (case-insensitive):

| Language | All 50k tokens | Letters-only tokens | What the missing ones are |
|---|---|---|---|
| en | 7,371 missing (14.7 %) | 6,738 of 49,367 (13.6 %) | apostrophe-less contractions (`dont`, `thats`, `didnt`, `hes`, `theres`), web slang (`haha`, `lmao`, `wtf`, `tbh`, `idk`, `cuz`, `alot`), brands/names (`fifa`, `xbox`, `lebron`, `uber`, `wwe`), foreign words (`des`, `von`, `der`, `und`), fragments (`ve`, `ol`, `fi`, `ng`) |
| fr | 8,142 missing (16.3 %) | 7,764 of 49,622 (15.6 %) | wordfreq's own multi-word tokens (`jusqu'à`, `lorsqu'il`, `puisqu'il`), English words (`the`, `of`, `and`, `week`, `video`), unaccented spellings (`etat`, `etre`, `meme`, `tres`, `apres`, `etait`) and `oe` for `œ` (`coeur`, `oeuvre`, `soeur`, `oeil`), names (`fillon`), chat shorthand (`pq`) |

Read as: the dictionaries cover the vocabulary; what they miss is mostly text the autocorrect should leave alone (names, slang, foreign words) or should correct (`etat`, `dont`). `coeur`/`oeuvre`-type spellings are a product decision for the engine (see gaps).

**N-grams:**

| | en (eng_news_2024_300K) | fr (fra_news_2023_300K) |
|---|---|---|
| Sentences | 300,000 | 300,000 |
| Tokens incl. `<s>` (= `#total`) | 6,291,136 | 6,549,148 |
| Unigram types -> rows (count >= 2) | 135,566 -> 66,664 | 134,330 -> 73,395 |
| Bigram types -> rows (count >= 2) | 1,477,630 -> 399,107 | 1,137,845 -> 363,501 |
| Bigram tokens kept by the count >= 2 cut | 80.4 % | 86.6 % |
| `<num>` tokens | 128,783 | 110,625 |
| Top unigrams | the 350,347; `<s>` 300,000; to 165,544; and 156,994; of 148,099; a 147,832; `<num>` 128,783; in 124,707 | de 326,585; `<s>` 300,000; la 183,416; le 151,977; l' 131,546; à 128,370; les 117,267; et 114,074 |

The French top list shows the elision split working (`l'` 131,546 and `d'` 93,949 as their own tokens). 5,170 of the French sentences start lowercase (crawler artefacts); lowercasing everything makes that moot.

## 7. Random rows (20 per file, seed 20261203)

Reservoir samples taken by `build_all.py` (also in `data/build/build-report.md`). Public dictionary and news data.

`lexicon.tsv`:
```
aphone	fr	0.1202	
adsorbâmes	fr	0	
milliardaires	fr	2.51	
Cranwell	en	0.07762	proper
dominerions	fr	0.07	
préavisai	fr	0	
mannequinassent	fr	0	
tinter	en	0	
arbalétrières	fr	0	
mordancions	fr	0	
lieuses	fr	0	
préremplie	fr	0.0138	
Fundy	en	0.2399	proper
éclaireuses	fr	0.05888	
incommoderez	fr	0	
swops	en	0	
clope	fr	4.07	
écussonnoir	fr	0	
ébahira	fr	0	
stepladders	en	0.01445	
```

`unigrams_en.tsv`:
```
pozole	2
leaving	691
bewdley	5
ham	75
lg's	4
vitals	3
expectations	351
mcclintock	2
feelers	2
dysfunction	25
lhx	2
relocating	19
oscars	41
babysitter	4
adf	7
seamer	2
sniffs	4
als	9
wetherby	4
modified	80
```

`unigrams_fr.tsv`:
```
pfu	2
importance	601
revendiquées	7
pensais	76
lavaltrie	5
encadreront	3
balle	310
confectionnent	2
tsunoda	3
portefeuilles	28
cashback	2
hôtelier	21
fernando	43
visitera	6
franchissement	9
hoekstra	2
yorick	2
concertations	11
sella	2
redonner	81
```

`bigrams_en.tsv`:
```
nearby	table	3
frozen	fruit	3
are	mixed	2
be	here	78
have	waned	2
his	humor	3
become	isolated	2
states	at	4
of	unconditional	3
stadium	course	2
attacked	again	2
way	down	36
common	sense	54
sellers	and	2
planning	policies	3
press	time	4
bully	a	2
the	provision	25
providing	quality	4
netted	the	4
```

`bigrams_fr.tsv`:
```
poursuivant	leur	3
invite	en	3
courageux	qui	2
on	dit	97
mails	échangés	2
leur	compagnie	3
de	vermeer	2
syndicats	dénoncent	4
questionne	l'	3
le	nigeria	49
de	bertuzzi	2
et	sept	41
partenaires	de	65
ça	remet	2
salon	a	3
raconte	ses	4
donga	a	2
noms	des	28
remarquable	et	4
on	envisage	4
```

The lexicon sample is honest about the shape of the data: most French rows are rare verb forms with `fpm 0`. The engine should weight candidates by `fpm` (and treat `0` as "exists but is rare"), not by mere membership.

## 8. Known gaps

1. **Leipzig license not re-verified.** The terms page is behind a bot check; a human should open <https://wortschatz.uni-leipzig.de/en/usage> once and record whether downloads are CC BY (then the n-gram tables can ship) or CC BY-NC (then they stay build-only, or we switch the bigram source to Wikipedia dumps, CC BY-SA). The attribution file already names the corpora and the LREC 2012 paper.
2. **SCOWL came as Hunspell packages, not the SCOWL tarball**, so `abbr` for dot-less abbreviations relies on a hand list (`ABBR_EN` / `ABBR_FR` in `build_lexicon.py`) and `proper` on stem casing. Hunspell dictionaries do not mark proper nouns; capitalised stems are the only signal. Capitalised common words that SCOWL lists in capitals (`Mme` in English, brand names like `iPhone`) therefore get `proper` or nothing according to their first letter. Hunspell's own `KEEPCASE` flag (158 French stems, e.g. unit symbols) is not exported.
3. **`nosuggest` is only as good as the dictionaries' lists.** SCOWL's README says its taboo list is a best effort, not complete; Grammalecte's list is broader (units, numerals, currency codes, see §6). Neither covers the user's own sensitivities; the engine's suppression learning (§6.1 of the SPEC) remains the backstop.
4. **Variant flags are per spelling, not per word**: `program` (all three lists, no flag) vs `programme` (`gb,ca`) is right, but SCOWL's GB-large list contains both `-ise` and `-ize` spellings, so `organize` carries no flag and only `organise` is marked `gb`. For "which spelling does this user prefer" the engine needs its own learning anyway.
5. **No `oe` -> `œ` handling**: `coeur`, `oeuvre`, `soeur`, `oeil` are not in the French lexicon (Grammalecte only has the ligature). Many French keyboards have no `œ`; the engine should decide whether to correct `coeur` -> `cœur` (Word does) or to accept both. If "accept", add `oe` variants at build time (one line in `build_lexicon.py`).
6. **French forms with elision prefixes and clitic suffixes are deliberately excluded** (`l'école`, `qu'il`, `abaisse-t-il`): the tokeniser and the engine's boundary rules see them as separate tokens. If the engine ever treats `'` or `-` as word-internal, the expander flags `_skip_fr_prefix` / `_skip_fr_suffix` can be turned off. Related: SPEC §5 hard-gates any token with an inner `'`, which means `l'ecole` typed as one unit is never corrected; the engine will need to split at the elision apostrophe to get French accent restoration after `l'`, `d'`, `qu'`.
7. **fpm coverage**: 36 % of English and 67 % of French forms have `fpm 0`. Lexique helps French only for forms it lists (~140k). An extra source for rare inflections (e.g. the Leipzig unigram counts themselves, or a Wikipedia count) could be folded in later; the contract allows any per-million source.
8. **`<num>` token** in the n-gram files is not in the contract (see §9).
9. **Leipzig is news**: no chat, no second person, few contractions (`don't` 3,871 vs `the` 350,347). A conversational source (OpenSubtitles is license-grey; the user's own text is the real target, via §6 learning) would balance it.
10. **The 50k-coverage check is case-insensitive and counts wordfreq's tokens as given**: wordfreq's French list contains multi-word tokens (`jusqu'à`) that no lexicon can match; the "letters-only" column excludes digits but not those.
11. Lexique's `Lexique383.zip` download link is live but the lexique.org front page only advertises Lexique 4.15 (CC BY-SA 4.0 as well). 3.83 was used as the brief asked; upgrading is a path change.

## 9. Contract notes

Nothing in the contract had to be broken. Two things the contract does not say that the files now rely on; the engine team should confirm they are fine or the contract should name them:

- **`<num>`**: tokens containing a digit are emitted as the literal token `<num>` in `unigrams_*.tsv` and `bigrams_*.tsv` (128,783 / 110,625 occurrences). It keeps `<num> euros` from becoming a false `paid euros` bigram. If unwanted, drop the rows containing `<num>` on load; the `#total` line counts them.
- **`#total` placement and meaning**: it is the second line of each unigram file (right after the header) and counts all tokens before the count >= 2 cut, `<s>` included. `<s>` also has a normal unigram row (300,000) so `P(w | <s>)` can be computed from the bigram file alone.
- **Elision tokens in the lexicon**: `l'`, `d'`, `j'`, `m'`, `t'`, `s'`, `n'`, `c'`, `ç'`, `qu'`, `jusqu'`, `lorsqu'`, `puisqu'`, `quoiqu'` are `fr` rows (no flag). They are not in the Hunspell dictionary as words (they are prefixes) but they are tokens in the n-gram files and will be tokens in the engine, so they are "known". Contract wording "the dictionary's own casing" still holds.
- `nosuggest` (added to the contract on 2026-12-03) is emitted: 69 `en` forms (31 stems) and 1,340 `fr` forms (550 stems).
