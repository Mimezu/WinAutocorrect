# tools/eval: M1 evaluation test sets

Builds the test sets described in `docs/M1-DATA-CONTRACT.md` (format) and
`docs/research/02-correction-engine.md` §8 (what they measure). Results and known weaknesses
are written up in `docs/research/M1-eval.md`.

## Run

```
py -I tools/eval/build_sets.py            # everything, idle priority, validates at the end
py -I tools/eval/build_sets.py --only caps,clean
py -I tools/eval/build_sets.py --offline  # never call BridgeControl; use tools/eval/generated/
py -I tools/eval/build_sets.py --refresh-llm   # regenerate the LLM sentences and names
py -I tools/eval/validate.py              # validate data/eval and data/eval-private
```

Python 3.12, standard library only. `-I` keeps the interpreter from importing anything from
the data folders (the downloads are untrusted). All randomness is seeded (`--seed`, default
20261203), so a rebuild gives byte-identical files as long as the sources and the LLM cache are
unchanged.

## Inputs

| Folder | Content | Who writes it |
|---|---|---|
| `data/eval-src/<source>/` | downloaded error corpora, one folder each; `SOURCES.txt` lists URLs and licenses | downloaded once by hand / this task; not in git |
| `data/eval-src/_cache/` | word counts and sentence pools derived from the sources (safe to delete) | `lexicon.py`, `sentences.py` |
| `data/raw/leipzig_*`, `data/raw/lexique383` | the pipeline's downloads, read only | `tools/data` |
| `data/build/lexicon.tsv` | used as an extra word list when it exists | `tools/data` |
| `tools/eval/generated/*.json` | cached BridgeControl answers (generic prompts only) | `llm.py`; in git |
| WoW Forever addon Lua + SavedVariables | capitalised tokens for the private names set; read only, never leaves the machine | `set_names.py` |

## Outputs

Public (`data/eval/`, in git): `typos_en.tsv`, `typos_fr.tsv`, `accent_cross.tsv`, `caps.tsv`,
`mixed.tsv`, `names.tsv`, `clean_en.txt`, `clean_fr.txt`, `clean_mixed.txt`, `ATTRIBUTION.md`.

Private (`data/eval-private/`, not in git): `typos_en.tsv`, `typos_fr.tsv`, `names.tsv`,
`clean_user.txt` (placeholder for the user's own text).

Row ids are `<set>-<nnnn>` in public files and `<set>p-<nnnn>` in private files, so the two
files of a set can be concatenated. Every row carries `src=<source>` so the harness can report
per source.

## Modules

- `evalcommon.py`: paths, `Row`, TSV writer, NFC, Damerau-Levenshtein, tokeniser, field cleaning.
- `keyboard.py`: US-International QWERTY and AZERTY geometries; seeded typo generator
  (adjacent-key substitution, transposition, doubling, omission, adjacent insertion; 1 edit,
  15 % two edits; result guaranteed to be a non-word and never a digit or symbol).
- `lexicon.py`: word counts from Tatoeba, Leipzig, Lexique 3.83 and `data/build/lexicon.tsv`.
  `is_word` (permissive, for "the typo must be a non-word") vs `is_strict_word` (well-edited
  sources only, for "is this a real-word error").
- `sentences.py`: reservoir-sampled clean sentence pools (Tatoeba, Leipzig), cached.
- `sources.py`: parsers for Wikipedia LCM, Norvig, Mitton (Birkbeck), WiCoPaCo, GitHub Typo Corpus.
- `llm.py`: BridgeControl client with per-call JSON cache.
- `set_*.py`: one module per set; `build_sets.py` orchestrates; `validate.py` checks the contract.

## Adding a source

Add a parser to `sources.py`, use it in the relevant `set_*.py`, give the rows a `src=` tag,
decide public vs private from the license (anything non-commercial, unstated or personal is
private), and record the URL and license in `data/eval-src/SOURCES.txt` and `docs/research/M1-eval.md`.
