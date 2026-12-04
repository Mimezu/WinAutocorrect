# M1 data contract

The data pipeline, the test sets and the engine crate are built in parallel, so they meet at these plain-text files. All files are UTF-8, NFC, tab-separated, with a header line, `\n` line ends, and no quoting (fields never contain tabs or newlines).

## Folders

| Folder | What | In git? |
|---|---|---|
| `data/raw/` | Downloads, one subfolder per source, untouched | No |
| `data/build/` | Pipeline output: the files below | No (rebuilt by `tools/data/build_all.py`) |
| `data/licenses/` | One license/attribution file per shipped source | Yes |
| `data/eval/` | Test sets whose sources allow sharing | Yes |
| `data/eval-private/` | Test sets that are non-commercial, unclear, or built from the user's own files | No |
| `tools/data/` | Python pipeline scripts (+ `tools/.venv`, not in git) | Yes |
| `crates/engine/` | The Rust engine crate | Yes |

## Pipeline output (`data/build/`)

`lexicon.tsv`: one row per (form, language).
```
form	lang	fpm	flags
the	en	50000.12	
été	fr	312.4	
Paris	fr	140.2	proper
lundi	fr	55.0	fr_lower
colour	en	30.1	ca,gb
color	en	45.3	us,ca
```
- `form`: the dictionary's own casing (lowercase for ordinary words, capitalised for proper nouns in the dictionary).
- `lang`: `en` or `fr`. A form valid in both languages has two rows.
- `fpm`: frequency per million words (wordfreq or Lexique). `0` if unknown.
- `flags`: comma list, may be empty. `proper` (a dictionary proper noun), `abbr`, `fr_lower` (French days, months, nationality adjectives, languages: never capitalised mid-sentence), `us` / `gb` / `ca` (English spelling variants), `nosuggest` (a valid word that is never offered as a correction: slurs and taboo words, from the dictionaries' NOSUGGEST stems).
- French elision prefixes (`l'`, `d'`, `qu'`, `j'`, `n'`, `s'`, `c'`, `m'`, `t'`, `jusqu'`, `lorsqu'`, `puisqu'`…) are rows of their own with `lang=fr`. The engine splits `l'ecole` into `l'` + `ecole` before the hard gates, so an elision apostrophe is not an "inner apostrophe". The same goes for the right curly apostrophe ’.

`unigrams_en.tsv`, `unigrams_fr.tsv`: `word	count` from the bigram corpus, lowercased. Line 2 is `#total	N`, counted before pruning and including `<s>`.

`bigrams_en.tsv`, `bigrams_fr.tsv`: `w1	w2	count`, lowercased, count ≥ 2. `<s>` marks a sentence start, and `<num>` stands for any number.

`SOURCES.md`: each source with URL, version, date, license, file hash, and what it fed.

## Test sets (`data/eval/` and `data/eval-private/`)

Each `*.tsv` file:
```
id	context_before	typed	expected	tags
en-0001	I went to	teh	the	lang=en;kind=typo
fr-0042	Je vais à l'	ecole	école	lang=fr;kind=accent
nm-0007	Then	Thrallmar	Thrallmar	lang=en;kind=name;first=yes
nm-0008	We met in Thrallmar, and	Thrallmar	Thrallmar	lang=en;kind=name;window=Thrallmar|Hellfire
cl-0100	je pense que	that's	that's	lang=mix;kind=clean
```
- `context_before`: the text before the word in the same field (may be empty = field start).
- `typed`: the word as typed, ending at a boundary.
- `expected`: what the engine must output. `expected == typed` means "must not change".
- `tags`: `;`-separated `key=value`.
  - `lang=en|fr|mix`
  - `kind=typo|accent|caps|name|clean|realword`
  - `first=yes`: the name's first sighting
  - `window=a|b|c`: words visible in the window
  - `boundary=<char>`: the key that ended the word (default: space)
  - `layout=us-intl|azerty`
  - `src=<source>`

Plain-text clean files `clean_*.txt`: running text in which no word may change.

## Engine side

The engine reads `data/build/*.tsv` through its own `build-data` binary, which writes compact binary artifacts (fst, indexes) to `data/build/bin/`. Binary formats belong to the engine. The pipeline only promises the TSVs above.
