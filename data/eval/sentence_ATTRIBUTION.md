# Attribution for the sentence-level evaluation set

`sentence_en.tsv` and `sentence_fr.tsv` are test data for WinAutocorrect's sentence model, built by
`sent-eval --build` (crates/sentence/src/bin/sent-eval.rs) from the public sets in this folder only.

- The sentences come from `clean_en.txt`, `clean_fr.txt` and the context sentences of `typos_en.tsv`
and `typos_fr.tsv`, which come from [Tatoeba](https://tatoeba.org), licensed
[CC BY 2.0 FR](https://creativecommons.org/licenses/by/2.0/fr/). The individual sentences were written
by Tatoeba contributors (see `ATTRIBUTION.md`).
- The `typed` column is the same sentence with one error put in by the program (a keyboard slip, an
extra key, a swapped confusable word, a dropped apostrophe, a verb agreement slip, a French
homophone or -er / -é ending; in `grammar_en.tsv` and `grammar_fr.tsv`, built from the same
sentences: another form of the same word, wrong for agreement, number or tense). The errors are synthetic; the rows are distributed under the same
CC BY 2.0 FR terms as the sentences.
- Nothing from `data/eval-private/` and nothing written by the user is in these files.
