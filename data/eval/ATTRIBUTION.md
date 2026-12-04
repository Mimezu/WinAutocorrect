# Attribution for the public evaluation sets

These files are test data for WinAutocorrect, built by `tools/eval/build_sets.py`.

- `typos_en.tsv` rows tagged `src=wikipedia-lcm`: misspelling pairs from
  [Wikipedia: Lists of common misspellings / For machines](https://en.wikipedia.org/wiki/Wikipedia:Lists_of_common_misspellings/For_machines),
  CC BY-SA 4.0. Those rows are therefore CC BY-SA 4.0.
- Sentences used as context in `typos_en.tsv`, `typos_fr.tsv`, `caps.tsv` and the running text of
  `clean_en.txt` and `clean_fr.txt` come from [Tatoeba](https://tatoeba.org), licensed
  [CC BY 2.0 FR](https://creativecommons.org/licenses/by/2.0/fr/). The individual sentences were
  written by Tatoeba contributors; the per-language exports used are
  `downloads.tatoeba.org/exports/per_language/{eng,fra}/*_sentences.tsv.bz2` (December 2026).
- `mixed.tsv`, `clean_mixed.txt` and `names.tsv`: generated for this project (LLM-generated
  sentences and invented names, plus programmatically invented names), no third-party text.

Rows derived from sources with non-commercial or unstated licenses (Birkbeck/Mitton, Norvig's
test sets, WiCoPaCo, GitHub Typo Corpus, Leipzig sentences) are kept in `data/eval-private/`
and are not distributed.
