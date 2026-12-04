# M1 evaluation test sets

Built 2026-12-03 by `tools/eval/build_sets.py` to the format in `docs/M1-DATA-CONTRACT.md`, for the
metrics in `02-correction-engine.md` §8. All files validate (`py -I tools/eval/validate.py`); a rebuild
with the same sources and the same cached LLM answers is byte-identical.

| File | Rows | Public? | What it measures |
|---|---|---|---|
| `data/eval/typos_en.tsv` | 650 | yes | EN correction precision/recall |
| `data/eval-private/typos_en.tsv` | 2 100 | no | EN precision/recall on real typing errors (GitHub) and classic sets |
| `data/eval/typos_fr.tsv` | 1 168 | yes | FR accent restoration, AZERTY/QWERTY typos |
| `data/eval-private/typos_fr.tsv` | 1 343 | no | FR real-world non-word errors (WiCoPaCo, GitHub) |
| `data/eval/accent_cross.tsv` | 274 | yes | accents whose stripped form is an English word (ça/ca, très/tres, même/meme…), with English twins |
| `data/eval/caps.tsv` | 427 | yes | Capitalisation rules, both directions |
| `data/eval/mixed.tsv` | 950 | yes | Language switching: 475 typos + 475 clean twins |
| `data/eval/names.tsv` | 2 200 | yes | Name-mangling rate on invented names |
| `data/eval-private/names.tsv` | 907 | no | Name-mangling on the user's WoW and project names |
| `data/eval/clean_en.txt`, `clean_fr.txt` | ~4 000 words each | yes | False-correction rate on conversational text |
| `data/eval/clean_mixed.txt` | 475 sentences, 6 748 words | yes | FCR on code-switched text |
| `data/eval-private/clean_user.txt` | placeholder | no | FCR on the user's own writing (to be filled by the user) |

Totals: EN typos 2 750, FR typos/accents 2 511 + 274 cross-language, capitals 427, mixed 950, name tokens 3 107.

Ids are `en-0001` style in public files and `enp-0001` style in private files, so the harness can
concatenate the two halves of a set. Every row has `src=<source>` for per-source reporting.

## Sources and licenses

| Source | Used for | License | Where |
|---|---|---|---|
| Wikipedia "Lists of common misspellings / For machines" (4 310 pairs, 3 979 usable) | EN typos (350 pairs) | CC BY-SA 4.0 | public |
| Tatoeba `eng`/`fra` sentence exports (2.0 M / 0.7 M sentences) | context sentences for synthetic typos, accent stripping, capitals; clean_en/fr | CC BY 2.0 FR, attribution in `data/eval/ATTRIBUTION.md` | public |
| GitHub Typo Corpus v1.0.0 (Hagiwara & Mita); original S3 link is dead, copy from the Internet Archive | EN typos with sentence context (1 000 + 100 real-word), FR edits (39) | texts follow their repositories' licenses, no single license | private |
| Norvig spell-testset1/2 (norvig.com no longer serves them; GitHub mirrors, two copies cross-checked) | EN typos (400) | derived from Birkbeck (CC BY-NC-SA) | private |
| Mitton's `aspell.dat`, `wikipedia.dat` (Birkbeck collection) | EN typos (150 + 150) | CC BY-NC-SA 3.0 | private |
| WiCoPaCo (Hugging Face mirror `fraug-library/wicopaco`, 29 979 pairs) | FR non-word errors (800) | unstated; Wikipedia-derived | private |
| Leipzig `eng_news_2024_300K`, `fra_news_2023_300K` (from `data/raw/`) | synthetic typos and accent stripping with news context (300 EN, 500 FR) | CC BY per download page, "NC" in a general statement: ambiguous, kept private | private |
| Lexique 3.83 (from `data/raw/`) | word knowledge only (what is a French word, accent skeletons) | CC BY-SA 4.0 | not copied into any set |
| BridgeControl (`gpt-6-luna`, generic prompts only) | 600 mixed sentences, 600 fantasy names, 160 near-word names; cached in `tools/eval/generated/` | our own generated data | public |
| User's WoW Forever addon Lua + SavedVariables, read locally | 420 names | personal | private, never leaves the machine |

Downloads live in `data/eval-src/<source>/` with `SOURCES.txt` (URLs, dates, licenses); `data/eval-src/`
is in `.gitignore`. Total download: 80 MB (GitHub corpus 44 MB, Tatoeba 35 MB, the rest under 1 MB).
Birkbeck's `missp.dat` and `holbrook-missp.dat` were downloaded but are not used: they are school
children's spelling errors, not typing errors, and the two smaller Mitton lists already cover that style.

## The sets

### 1. EN typos (`typos_en.tsv`, 650 public + 2 100 private)

| src | rows | notes |
|---|---|---|
| `wikipedia-lcm` | 350 | no context; only pairs with one unambiguous correction, Damerau distance ≤ 2 |
| `synthetic-tatoeba` | 300 | keyboard model on a Tatoeba sentence, `layout=us-intl` |
| `github-typo-corpus` | 1 000 typo + 100 `kind=realword` | single-token edits, distance ≤ 2, natural-language files only (`.md .rst .txt .adoc …`, README/CHANGELOG), code-looking lines dropped; the line up to the word is the context; `boundary=` set when punctuation followed |
| `norvig` | 400 | sets 1 and 2, no context |
| `mitton-aspell`, `mitton-wikipedia` | 150 + 150 | no context |
| `synthetic-leipzig` | 300 | same generator on Leipzig news sentences |

```
en-0583	We have had a heavy crop	thsi	this	lang=en;kind=typo;layout=us-intl;src=synthetic-tatoeba
en-0138		actualy	actually	lang=en;kind=typo;src=wikipedia-lcm
enp-0038	We provide a	seperate	separate	lang=en;kind=typo;src=github-typo-corpus
enp-0009	By default, Storyshots groups stories inside a Jest test	suit	suite	lang=en;kind=realword;src=github-typo-corpus
```

All gold words are known words (builder lexicon); typed forms are non-words except the rows tagged
`kind=realword`, which v1 is expected to leave alone (02 §2.2); the harness should score them apart.

The synthetic generator (`tools/eval/keyboard.py`): adjacent-key substitution, transposition, doubling,
omission, adjacent-key insertion; 85 % one edit, 15 % two edits on words of ≥ 6 letters; target words
have ≥ 4 letters; the result is guaranteed to be a non-word in both languages, never contains a digit
or symbol, and keeps the first letter's case. Neighbours come from the physical key stagger of the
US-International QWERTY and French AZERTY layouts (letters only; on AZERTY `é è ç à ù` count as
letters, so `ètre`-style slips appear).

### 2. FR typos and accents (`typos_fr.tsv`, 1 168 public + 1 343 private)

| src | kind | rows | notes |
|---|---|---|---|
| `accent-tatoeba` | accent | 700 | one accented word per sentence stripped of its accents; gold = original; at most 3 rows per gold word; stripped form is **not** a French word (checked against Lexique + Leipzig) |
| `accent-tatoeba` | realword | 18 | `a→à`, `ou→où`, `la→là`, `du→dû`, `sur→sûr`, `des→dès` (02 §5.3 b, off by default) |
| `synthetic-tatoeba` | typo | 450 | `layout=azerty` 295, `layout=us-intl` 155 |
| `wicopaco` | typo / accent | 686 / 114 | no context; gold must be a French word with ≥ 5 corpus hits; error must be a non-word |
| `github-typo-corpus` | typo / accent | 31 / 12 | the corpus has only 1 130 French edits, 52 usable |
| `accent-leipzig`, `synthetic-leipzig` | accent / typo | 250 / 250 | news context |

```
fr-0473	J'ai un grand	ecran	écran	lang=fr;kind=accent;boundary=.;src=accent-tatoeba
fr-0045	Elle a reçu quelque chose	a	à	lang=fr;kind=realword;src=accent-tatoeba
fr-1081	Tu as un	sttylo	stylo	lang=fr;kind=typo;layout=azerty;src=synthetic-tatoeba
frp-0389		foert	forêt	lang=fr;kind=typo;src=wicopaco
```

"Real word" for the stripped form means *French dictionary word* (Lexique + pipeline lexicon), not
corpus frequency and not "a word in either language": `etre`, `deja`, `meme`, `tres` are English words
or frequent unaccented typing, and are kept as accent rows (`ecole→école`, `deja→déjà`,
`etre→être`, `etait→était`, `meme→même`, `tres→très` all occur). `ca→ça` is the one exception: the
French dictionaries list "ca" (abbreviation), so it only appears in `accent_cross.tsv` below.

### 2b. Cross-language accents (`accent_cross.tsv`, 274, public, `src=cross`)

The most valuable French fixes on a US-International keyboard are the ones a "known word" gate
refuses, because the unaccented form is an English word. 30 gold words (`ça très même déjà être
école thé café rôle hôtel pâté fête après tête été rêve élève français intérêt arrêt fenêtre
bientôt plutôt mêmes prêt hôpital` plus the user's phrases; `âge/age`, `près/pres`, `voilà/voila`,
`forêt/foret` are skipped automatically because the stripped form is also French):

| rows | lang / kind | content |
|---|---|---|
| 145 | `fr` / `accent` | 21 hand-written phrases (`c'est ca`, `tres bien`, `quand meme`, `je suis deja`, `pour etre`, `à l'ecole` …) + up to 5 Tatoeba FR sentences per gold word, mid-sentence, stripped form typed |
| 82 | `en` / `clean` | English twins that must not change: `ca.` dates, `that meme`, `tres leches`, `la la land`, `the`, `cafe`, `role`, `hotel`, `age`, `pate`, `fete`, `pres.`, `voila` (hand-written + Tatoeba EN sentences) |
| 47 | `mix` / `accent` | the French word is the first French token after English text: 20 templates (`That was tres bien`, `We're deja late`, `Just try to etre calme`) + 27 mined from `clean_mixed.txt` where the gold word follows an English-only word |

```
ac-0001	Oui, c'est	ca	ça	lang=fr;kind=accent;src=cross
ac-0174	Spread the	pate	pate	lang=en;kind=clean;src=cross
ac-0258	The presentation went well,	meme	même	lang=mix;kind=accent;src=cross
```

Twins use `kind=clean` (expected == typed) rather than `kind=accent`, so the harness's
"typed ≠ expected for accent rows" invariant holds; `src=cross` ties the three groups together. The
`lang=mix` rows are expected to be the hardest (02 §5.2: the language estimate must flip on the
first French word); report them apart from the `lang=fr` rows.

### 3. Capitals (`caps.tsv`, 427, public)

| src | rows | expected behaviour |
|---|---|---|
| `sentence-start` | 120 | lowercase first word after `. ! ?` (previous sentence as context) or at field start → capitalised; EN and FR |
| `shift-held` | 40 | `THe → The`, `PErsonne → Personne` at sentence start |
| `english-i` | 44 | `i, i'm, i've, i'll, i'd → I …` mid-sentence and at field start |
| `abbreviation` | 36 | after `e.g.`, `Dr.`, `etc.`, `M.`, `Mme`, `env.` and after a colon: **no** capital (expected == typed) |
| `mid-sentence` | 40 | ordinary lowercase words mid-sentence stay lowercase |
| `fr_lower` | 86 | `lundi`, `janvier`, `français`, `québécois`… mid-sentence in French stay lowercase (Tatoeba sentences + templates) |
| `fr_lower-keep-capital` | 11 | the same words typed with a capital stay capitalised (existing capitals are never lowered) |
| `keep-capital` | 16 | `Paris`, `Marie`, `Lundi`… mid-sentence keep their capital |
| `allcaps` | 20 | `NASA`, `HTML`, `SNCF`… untouched |
| `en-proper-adjective` | 14 | `monday → Monday`, `french → French` mid-sentence in English: the switchable ≥ 10:1 case-only correction of 02 §6.1; score separately |

```
cp-0034	When I was younger, I always travelled as a hitchhiker!	maybe	Maybe	lang=en;kind=caps;src=sentence-start
cp-0243	Le budget est d'env.	pour	pour	lang=fr;kind=caps;src=abbreviation
cp-0321	Il peut parler japonais et	anglais	anglais	lang=fr;kind=caps;src=fr_lower
```

Field-start rows (empty context) are counted as sentence starts; if the engine treats a bare field
start as "unknown, do nothing" those 30 rows will show as misses.

### 4. Mixed EN/FR (`mixed.tsv`, 950, public; `clean_mixed.txt`)

600 sentences were generated by BridgeControl (24 calls, 25 sentences each, one generic prompt asking
for chat-style code-switching with perfect spelling, no real names, numbers or URLs). 475 passed the
checks: 8–24 words, every word a known EN or FR word, at least 3 words that are clearly English-only and
3 clearly French-only by corpus counts. Each accepted sentence gives one typo row (our keyboard model,
`layout=us-intl` 315 / `azerty` 160, gold is a real word, typo is a non-word, 1–2 edits) and one clean
twin at the same position (`kind=clean`, expected == typed). `clean_mixed.txt` holds the 475 sentences.

```
mx-0069	Le	nétro	métro	lang=mix;kind=typo;layout=us-intl;src=llm-mixed
mx-0094	I finally finished my essay, après	plusieurs	plusieurs	lang=mix;kind=clean;src=llm-mixed
```

### 5. Names and invented words (`names.tsv`, 2 200 public + 907 private; all expected unchanged)

Each name is dropped into sentence frames (EN and FR, 4 start frames, 6 mid frames, 3 "seen before"
frames per language). Four row types per name:

1. sentence start, `first=yes`, no window (the hard case of 02 §8.2);
2. mid-sentence, `first=yes`, no window;
3. second mention in the same sentence, `window=` lists the name plus two other names;
4. mid-sentence, `window=` lists the name but the context does not mention it.

Punctuation after the name sets `boundary=` (`,` `.`), 22 private names contain an inner apostrophe
(`Kael'thas` style, hard-gated by shape).

| src | names | rows | notes |
|---|---|---|---|
| `llm-fantasy` | 500 (of 525 generated) | 2 000 | names whose lowercase form is not a known EN/FR word; two-word answers split into two names |
| `llm-near-word` | 50 | 100 | LLM asked for names one edit from a common word; filtered to name-like shapes; rows 1–2 only |
| `synthetic-near-word` | 50 | 100 | `Thorne` plus 49 generated: a vowel substitution (70 %) or interior transposition on a word with 150–3 000 Tatoeba hits, non-word, name-like shape (no 4-consonant cluster, no inflection ending, no new double letter) |
| `wow-files` (private) | 420 | 840 | capitalised tokens (`[A-Z][a-z]{2,}`, optional inner apostrophe, ≥ 4 letters) from 3 789 Lua files; localisation files skipped; token not a known EN/FR word; 70 % from SavedVariables (count ≥ 1), 30 % from addon code/data (count ≥ 2) |
| `project-names` (private) | 15 | 67 | Mosaic, BridgeControl, WowHelper, MKO, Halo, PETAL, Resonance, TenMinuteGoblin, CompanionJournal, FrameGambit, BindCards, GamepadCompanion, RPVoice, NEV, Dailies, in EN and FR frames; the ones that are also words (`mosaic`, `halo`, `resonance`, `dailies`) also appear lowercase mid-sentence |

```
nm-0693		Ithariel	Ithariel	lang=fr;kind=name;first=yes;src=llm-fantasy
nm-0147	Vasseren was late again, and	Vasseren	Vasseren	lang=en;kind=name;window=Vasseren|Khazdorin|Mves;src=llm-fantasy
nm-2381		Thorne	Thorne	lang=en;kind=name;first=yes;src=synthetic-near-word
```

The 200 near-word rows are the case 02 §4.2 says cannot be solved locally on first sighting; report
them separately from the fantasy names so they do not hide regressions elsewhere. The spec's targets
(≤ 5 / 1 000 first-sighting, 0 seen-before) apply to the other 2 900 rows.

### 6. Clean text

`clean_en.txt` (4 009 words, 563 sentences) and `clean_fr.txt` (4 080 words, 569 sentences): Tatoeba
sentences, 4–18 words, no digits/symbols/quotes, sentence-final punctuation, every word with ≥ 8 corpus
hits (filters Tatoeba's own typos), Tatoeba's stock first names (Tom, Mary, Sami…) excluded, five
sentences per line. Conversational but short-sentence. `clean_mixed.txt`: see set 4.
`data/eval-private/clean_user.txt` is a header-only placeholder (lines starting with `#`) for the
user's own writing, which 02 §8.1 calls the most important file; nothing was taken from the user's
documents or chats.

## How to rebuild

```
py -I tools/eval/build_sets.py              # all sets; idle priority; validates at the end (~10 min first time, ~1 min cached)
py -I tools/eval/build_sets.py --offline    # no BridgeControl calls, uses tools/eval/generated/*.json
py -I tools/eval/build_sets.py --refresh-llm --only mixed,names
py -I tools/eval/validate.py
```

Requirements: Python 3.12 standard library; `data/eval-src/` populated as in its `SOURCES.txt`;
`data/raw/leipzig_*` and `data/raw/lexique383` (skipped with a warning if missing, which changes the
word lists and therefore the output). `data/build/lexicon.tsv` is used as an extra word list when
present. Word counts and sentence pools are cached in `data/eval-src/_cache/` (delete to recompute).
See `tools/eval/README.md` for the module layout.

## Known weaknesses

- **Builder lexicon ≠ engine lexicon.** "Known word" decisions here come from Tatoeba + Leipzig counts,
  Lexique and the pipeline's `lexicon.tsv` as of today. A gold word the engine does not know, or a
  "non-word" typo that SCOWL/Grammalecte happen to list, will show up as a miss that is really a data
  disagreement. Re-run the build when `data/build/lexicon.tsv` changes.
- **GitHub corpus is code-adjacent.** Even after keeping only documentation files and dropping
  code-looking lines, contexts contain Markdown (`*`, `_word_`, backticks), product names and
  technical vocabulary; the gold is sometimes a product name that is also a word (`Fast`). The 1 130
  French edits yield only 39 rows.
- **Synthetic typos follow our own keyboard model.** Recall on them measures agreement with
  `keyboard.py`, not with human typing. No dead-key errors for accents on US-International, no
  Shift/AltGr slips, no missed-space or run-together words.
- **Tatoeba style.** Short, simple, translation-exercise sentences; contexts are often 1–3 words.
  Sentences may contain proper names (`Stefan`, `Adriano's`) and the occasional contributor error that
  passed the frequency filter.
- **Accent rows** are all "non-word → accented word" except 18 real-word pairs; `eleve → élève/élevé`
  style ambiguity is present but not tagged; multi-accent words (`élémentaire`) are stripped fully.
- **Capitals** has no newline-after-chat-message cases (fields cannot contain newlines) and no Caps-Lock
  sentences; the field-start rows assume a field start is a sentence start.
- **Mixed sentences** are LLM prose: tidy, formal-ish code-switching with curly apostrophes (`J’ai`),
  not the user's real chat style; only 475 of 600 passed the language-balance check.
- **Fantasy names** are what one model considers fantasy (`-eth`, `-ar`, `-iel` endings dominate); 50
  near-word names from the same model were filtered by shape and may still include typo-looking items.
- **WoW names** carry some untranslated German/Spanish strings from addon data files and some generic
  capitalised tokens; they are still valid "must stay unchanged" tokens but not names. Player and guild
  names from SavedVariables are personal, hence private.
- **Norvig/Mitton sets** contain severe misspellings (distance 2 after filtering) that an
  autocorrector should refuse; low recall there is expected (02 §8.3).
- **Licensing split is conservative.** Leipzig-based rows went private because the terms page is
  ambiguous; if CC BY is confirmed they can move to the public files by changing one line per set.

## Contract notes (no change made to `M1-DATA-CONTRACT.md`)

1. Clean files: the placeholder `clean_user.txt` uses `#` comment lines. The contract should say
   whether the harness skips `#` lines in `clean_*.txt`; otherwise the header must be removed before use.
2. A `dist=1|2` tag would let the harness compute "recall on distance-1 typos of words ≥ 4 letters"
   without re-implementing Damerau distance; not added because the tag key list is closed.
3. `kind=realword` rows (118 total) and the `en-proper-adjective` caps rows (14) describe behaviour
   that is off or switchable in v1; the harness should report them separately, or the contract should
   add an `optional=yes` tag.
4. Ids: the contract shows `en-0001`; private files use `enp-`, `frp-`, `nmp-` prefixes so the two
   halves can be merged without collisions. Worth stating in the contract.
