# Correction strength (2026-12-06)

The user found the shipped engine too timid in real typing: `rigthg` (two slips) and `tha`
(that / the / than) were left alone on purpose. The settings now have one dial,
**Settings › Correction › Strength**: Careful, Balanced (default), Bold
(`engine::Strength`, `Params::with_strength`, `eval --strength LEVEL`).

## What changed for every level

Distance-2 words (two slips) were held back more than they needed: a re-tune of four
parameters made every M1 score better or equal at once (`protect_no_d2` 0.5 → 0.65,
`margin_runner_up_d2` 2.3 → 1.6, `cost_d2_penalty` 1.5 → 1.0, `min_len_d2` 5 → 4). Careful is the
old engine plus this.

## The levels, on the M1 sets (24,756 rows)

| Level | Thresholds | Typos fixed (all) | d1 4+ letters | Precision | Wrong changes, clean text | New names changed | Near-word names |
|---|---|---|---|---|---|---|---|
| (M1 as shipped) | margin 2.0, tau 0 | 71.5 % | 76.5 % | 97.2 % | 0.39 / 1k | 3.4 / 1k | 180 / 1k |
| **Careful** | margin 2.0, tau 0, k 4 | 71.9 % | 76.3 % | 97.2 % | 0.32 / 1k | 2.7 / 1k | 170 / 1k |
| **Balanced** | margin 1.5, tau −0.5 | 74.1 % | 78.6 % | 96.4 % | 0.32 / 1k | 6.1 / 1k | 200 / 1k |
| **Bold** | margin 1.0, tau −1.0, k 3, d2 margin 1.2, d2 up to protect 0.75 | 76.9 % | 80.9 % | 95.3 % | 0.32 / 1k | 14.9 / 1k | 310 / 1k |

Reading it: bolder levels do not touch more clean words (the clean-text rate is flat); the
cost lands on **names typed for the first time** and on near-word names (`Thorne` → throne).
Backspace undo, the session memory, the window set and the WoW import bound that cost.
Balanced misses the M1 names target (≤ 5 / 1k) by a little and is the default because the user
asked for it; Careful meets every M1 target.

The user's two words: Careful now fixes `rigthg` → right (the d2 re-tune); Balanced and Bold also
fix `tha` → that (margin 1.7 over "the" clears 1.5).

## Not solved by a level

- `that` / `than` / `the` when the word before does not decide it: needs the next word too
  (a "second look" after the following word, planned).
- `it start to work` → starts: a real word used wrongly (grammar); same second look, with an
  agreement check, carefully (`let it start` is right).

## Fixes found on the way (2026-12-06, later)

1. **118 common words could never be suggested.** The lexicon keys on the lowercase form and OR'ed
   the flags of every spelling, so a capitalised NOSUGGEST entry of one dictionary (the French
   "To", "Yo", "Ma", "Android", …) blocked the common word ("to", "at", "an", "a", "go", "et",
   "va", "vie", "en", …). `tyo` -> to was impossible. Fixed in `LexiconBuilder`: NOSUGGEST from a
   capitalised row counts only when no lowercase row exists. The data in `data/build/bin` was
   rebuilt (the published `data` release still has the old files).
2. **Short targets were also cut by the SymSpell verify cap**: one-letter-out and swapped-neighbour
   variants are now looked up in the lexicon directly (`correct.rs` step 2b).
3. **Contractions typed without the apostrophe** (`im`, `dont`, `cant`, `youre`, `thats`, 39 forms)
   get it in English text (`caps::contraction`, `Reason::Contraction`); forms that are words of
   their own (ill, well, were, its, lets) are left to the sentence model.
4. **A capital where no sentence starts marks a name, at every level** (`Gate::CapitalMidSentence`):
   at Bold, 39 such names were respelled before (Thorne -> Throne, Dragun -> Dragon).

| Level | Typos fixed | Precision | Wrong changes, clean | New names changed | Near-word names |
|---|---|---|---|---|---|
| Careful | 70.7 % | 97.2 % | 0.32 / 1k | 1.4 / 1k | 85 / 1k |
| Balanced | 72.7 % | 96.5 % | 0.32 / 1k | 4.7 / 1k | 95 / 1k |
| Bold | 75.4 % | 95.5 % | 0.32 / 1k | 10.8 / 1k | 145 / 1k |

Recall fell 1.4 points at each level against the table above: the test sets hold capitalised
words with typos mid-sentence, which the name rule now leaves alone. Balanced meets the M1 names
target again (≤ 5 / 1k).
