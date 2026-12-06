# M3b — grammar in the second look

Date: 2026-12-06. Crate: `crates/sentence` (nothing in `crates/engine` or `crates/app` was
changed). Test sets: `data/eval/sentence_{en,fr}.tsv` (M3, unchanged) and the new
`data/eval/grammar_{en,fr}.tsv`. Read docs/research/M3-sentence.md first: this file only says
what was added.

The request: understand the sentence (subject, agreement, singular or plural, past or
present) and propose corrections that fit it, in English and French.

Diagnosis: the model already read the whole sentence, but it only judged the alternatives it
was handed, and those were a fixed table. `the dogs barks`, `two dog`, `he has finish`,
`les enfant`, `ils mange` never reached it.

Result in one line (held-out half, Qwen3-0.6B, CPU): English noun number 85 % fixed, subject–verb
agreement at a distance 61 %, have / be + wrong verb form 58 %; French verb person 64 %, noun
number 56 %, participle with être 71 %, adjectives 41 %; the M3 rows also moved (French
homophones 56 → 76 %, English pronoun agreement 89 → 99 %). False changes on clean words:
English 2 of 5,287 (one place, in two rows; it was 0), French 2 of 6,803 (0.29 per 1,000; it was
0.88). The price: the model is asked after 36 % of the words instead of 10 %, at 70 ms each.

## 1. What was built

| Part | File | Work |
|---|---|---|
| Inflection families | `family.rs` (new) | The other forms of the typed word, built by rules and kept only when the engine's lexicon knows them (`lookup_str`, `lang`, `fpm_en` / `fpm_fr`): there is no part-of-speech data |
| New kinds | `confusion.rs` | `Number`, `VerbForm` (English), `Accord`, `Gender`, `Conjugation` (French), each with its margin |
| a / an | `candidates.rs` | `an` is offered for `a` before a vowel letter, `a` for `an` before a consonant letter (kind `Set`; the model knows `an hour`, `a user`) |
| The family rule | `review.rs` (`decide_split`) | A family form must also win at the word itself (`own_min`), and a tense change is handicapped (`tense_penalty`): §2 |
| A line before the text | `review.rs` (`PREAMBLE_EN`, `PREAMBLE_FR`) | The model reads "Here is a text written in correct English, with perfect grammar and spelling." (or the French line) before the user's text: §3 |
| Grammar test set | `inject.rs` (`grammar_sites`), `sent-eval --build` | Nine error types from the public sentences: §4 |
| Bench options | `bin/sent-eval.rs` | `--suite`, `--forms`, `--clean-file`, `--preamble-en/-fr`, `--gpu-layers`, `--verbose-llama`; any `--model` |
| GPU switch | `llm.rs` | `LlamaConfig::gpu_layers`, `verbose`; a Vulkan DLL folder is used as it is |

**English families** (`Families::english`): noun and verb -s (`dogs`, `watches`, `tries`,
`knives`), -ed and -ing with doubling and the silent e (`stopped`, `making`, `lying`), 109
irregular verbs (`go went gone`), be / have / do listed whole, 8 irregular plurals. The word
is taken back to every base its ending may hide, the forms of that base are built, and the
family is kept only if the typed word is one of them. `Number`: the pair differs by the -s
(dog / dogs, walk / walks, is / are, was / were). `VerbForm`: everything else (walk / walked,
went / gone).

**French families** (`Families::french`): 27 ending classes whose members sound alike or mark
agreement: `é ée és ées er ez`, `e es ent` (only when the infinitive in -er exists),
`ais ait aient`, bare / `e` / `s` / `es`, `eux euse`, `if ive`, `al aux`, `eau eaux elle`,
`is it`, `rs rt`, `ux ut`… plus 32 listed groups (`est sont es`, `a ont as`, `tout tous toute
toutes`, `vieux vieille`). An elided word in front is kept (`j'aime` → `j'aimes`, `l'enfant`).
`Accord`: the plural mark alone (enfant / enfants, cheval / chevaux). `Gender`: any other
change inside an agreement class (petit / petite, allé / allée). `Conjugation`: verb persons.

**Never** (as in M3, by construction): a capital inside a sentence, ALL-CAPS, any engine gate
but the two-letter and apostrophe ones, the user's own words. New: no family for the first
word of a sentence (what a form agrees with comes before it), none for the `nofam` words of the
table (function words, and pairs that are two words: his / hi, even / evening, comme / comment).

**A word the engine just corrected** needs nothing special: the text the reviewer reads holds
the engine's fix, a known word, and it gets its family like any other. `I need to verifies the
numbers` (the engine's wrong pick for a typo of `verify`) → `verify` (test
`a_known_word_gets_its_other_forms`).

**Cost control**: at most 4 family forms per word (`family_max`; number partners first, -ing
forms last, then by frequency), each at least 1 per million in English and 0.5 in French. A
word is looked at only when it has at least one alternative, as before.

## 2. The family rule

Three things were learned on the dev half and became rules.

1. **Who is to blame.** `The dogs barks`: read with the words after it, `dog` beats `dogs` by 8;
   the model would rather change the subject than the verb, and the user meant several dogs.
   What a form must agree with (determiner, subject, auxiliary) nearly always comes before it,
   so a family form must also win **at the word itself, read with the text before it only**,
   by `own_min` = 3. The score of each variant is already per token; the first tokens are the
   word's. No extra model pass.
2. **Tense is meaning.** `The dogs was` got `is` as often as `were`. A `VerbForm` alternative
   loses `tense_penalty` = 3 before the alternatives are compared, so the form that only fixes
   number or person goes first. This also gave back the M3 pronoun agreement (`it start` →
   `starts` against `started`): 72 % on dev without the penalty, 96 % with it.
3. **French gender is often not in the sentence.** `Elle a été frappée` → `frappé`,
   `aventurière` → `aventurier`: 11 of the 16 wrong French accord changes on dev were feminine
   forms made masculine. Gender changes are their own kind with a margin of 9; the plural mark
   alone keeps 5.

`Config::default()` (natural-log units; all set on the dev half, on the log of every look):

| Knob | Value | |
|---|---|---|
| `margin_number` | 5.0 | English -s |
| `margin_verb_form` + `tense_penalty` | 3.0 + 3.0 | 6 over the typed text, and 3 behind any number partner |
| `margin_accord` | 5.0 | French plural mark |
| `margin_gender` | 9.0 | |
| `margin_conjugation` | 5.0 | |
| `own_min` | 3.0 | family kinds only |
| `family_max` / `family_min_fpm` / `family_min_fpm_fr` | 4 / 1.0 / 0.5 | |
| `preamble_en`, `preamble_fr` | the two lines of §3 | |
| `family_en`, `family_fr`, `article` | on | French families only run where `candidates.french` is on (the app's setting) |
| every M3 knob | unchanged | `margin_set` 5, `margin_agreement` 3.5, `margin_participle` 4, `margin_spelling` 8, … |

## 3. The line before the text

Qwen3-0.6B, given nothing but the sentence, shrugs at grammar: `Yesterday I walk to school` →
`walked` by only +0.9, `It never start on time` → `starts` +1.5. With one line before the
user's text saying that what follows is correct English, the same two get +4.7 and +6.3, and a
right sentence (`I walk to school every day`) stays where it was (−0.8 → −1.3). The line is
decoded once and stays in the cached prefix (17 tokens).

Dev half, everything else equal (family margins at 99, so only the M3 kinds decide):

| | no line | with the line |
|---|---|---|
| confusion (their / there), 71 rows | 63 | 67 |
| fr-homophone (a / à), 79 rows | 40 | 62 |
| fr-participle (-er / -é), 70 rows | 39 | 48 |
| slips fixed by the second look (en + fr) | 52 | 60 |
| false changes, English / French | 0 / 4 | 1 / 1 |

And for the families at margins 5 / 6 / 5 / 5: French verb persons 34 right, 25 wrong without
the line; 62 right, 4 wrong with it. Only this one pair of lines was tried.

## 4. The grammar test set

`sent-eval --build` now also writes `grammar_en.tsv` (343 rows) and `grammar_fr.tsv` (405), from
the same 2,095 public sentences and with their own random draws, so `sentence_*.tsv` did not
change by one byte. Same format and the same dev / test split by sentence. With no part of
speech, a site is found by its neighbours:

| Type | Site (the clean sentence is taken as right) | Typed | Rows (test) |
|---|---|---|---|
| `en-sva` | is / are / was / were / has / does / don't, or the -s of a verb (irregular verbs and a list of 60 regular ones), not right after a subject pronoun | the partner: `The people in this town is` | 150 (72) |
| `en-number` | a noun after two…ten / many / several / these, or after a / an / one / each / every and closing its noun phrase | `three day`, `a meetings` | 82 (47) |
| `en-tense` | a past form in a sentence with yesterday / ago / last night… | the present: `Yesterday I see you` | 5 (2) |
| `en-tense-seq` | a past form in a sentence with another past verb | `She look like she was unconscious` | 32 (16) |
| `en-participle` | after have / has / had (+ adverb): a participle; after am / is / was…: an -ing form or an irregular participle | `I've came`, `is finally eat` | 74 (33) |
| `fr-number` | a noun after les / des / mes / deux…, or after un / une / cette / mon… | `les clé`, `un sujets` | 150 (72) |
| `fr-adj` | a four-form adjective after est / sont (+ adverb), or after une / la / un / ce | `Il est sûre`, `une puissant accélération` | 68 (32) |
| `fr-verb` | a verb after je / tu / il / elle / on / ils / elles / vous (a clitic may stand between) | `Je ne veut pas`, `Il aiment`, `Il sont` | 150 (75) |
| `fr-pp-etre` | a participle in -é after est / sont / était… | `Elles ne sont pas allée` | 37 (21) |

Limits, said plainly: the tense types are small because the sentences rarely carry a time
word (2 test rows: no number to report), and `en-tense-seq` is noisy (`he said he likes it` is
good English; `She look like` can be `looks` as well as `looked`, which the bench counts as a
wrong fix). The sentences are Tatoeba's and a few are wrong themselves (`un coupe de fil`).
A fix on another word that also makes the sentence right (`The dog barks`) counts as a false
change.

```
target\release\sent-eval --build
target\release\sent-eval                         # both sets, test half
target\release\sent-eval --suite grammar --dump-misses 40
target\release\sent-eval --set family=0 --set article=0 --set preamble=0     # M3 as it was
target\release\sent-eval --forms "went walk leaves"      # a word's family; --lang fr
target\release\sent-eval --clean-file my.txt             # text taken as right: counts only
```

## 5. Numbers (test half, 2,237 rows, 15,645 word boundaries)

"Before" is this build with the new parts off (`--set family=0 --set article=0 --set
preamble=0`): it gives M3's numbers to the digit. Qwen3-1.7B runs the same config (its dev
half asked for no other margins: lower ones doubled its false changes).

| Lang | Error type | Rows | Before | **0.6B** | 1.7B |
|---|---|---|---|---|---|
| en | en-number (two dog) | 47 | 0 % | **85 %** | 83 % |
| en | en-sva (the people is) | 72 | 0 % | **61 %** | 61 % |
| en | en-participle (has finish) | 33 | 0 % | **58 %** | 61 % |
| en | en-tense-seq (noisy) | 16 | 0 % | 13 % | 31 % |
| en | en-tense | 2 | 0 | 0 | 0 |
| en | agreement (it start) | 83 | 89 % | **99 %** | 96 % |
| en | confusion (their / there) | 79 | 94 % | 91 % | 96 % |
| en | apostrophe (the engine's) | 65 | 100 % | 100 % | 100 % |
| en | extra-key / slip-long / slip-short | 75 / 68 / 72 | 95 / 97 / 92 % | 95 / 97 / 92 % | 96 / 94 / 94 % |
| fr | fr-verb (ils mange) | 75 | 0 % | **64 %** | 85 % |
| fr | fr-number (les enfant) | 72 | 0 % | **56 %** | 64 % |
| fr | fr-pp-etre (elle est allé) | 21 | 0 % | **71 %** | 86 % |
| fr | fr-adj (elle est petit) | 32 | 0 % | **41 %** | 56 % |
| fr | fr-homophone (a / à) | 71 | 56 % | **76 %** | 86 % |
| fr | fr-participle (-er / -é) | 80 | 79 % | 84 % | 84 % |
| fr | extra-key / slip-long / slip-short | 74 / 84 / 69 | 86 / 88 / 88 % | 93 / 90 / 90 % | 95 / 93 / 93 % |

False changes by the second look on clean words (every word but the injected one):

| | Before | **0.6B** | 1.7B |
|---|---|---|---|
| English, M3 set (5,287 words) | 0 | **2 (0.38 / 1k)** | 2 (0.38 / 1k) |
| French, M3 set (6,803 words) | 6 (0.88 / 1k) | **2 (0.29 / 1k)** | 8 (1.18 / 1k) |
| English, grammar set (1,138 words) | 0 | 1 | 2 |
| French, grammar set (1,227 words) | 0 | 1 | 2 |
| Capitals inside a sentence touched (316) | 0 | 0 | 0 |
| Changes by kind, right / wrong (0.6B) | | number 84 / 0, agreement 82 / 1, set 126 / 0, spelling 51 / 0, participle 67 / 0, accord 57 / 2, conjugation 54 / 1, gender 5 / 0, **verb-form 21 / 4** | |

The false changes, all of them:
- 0.6B, English: `I haven't rung her back` → `rang` (a `VerbForm`; the same sentence twice in the
  set, so 2). In the grammar set: `I knew they are lying!` → `know` (the row's injected error is
  `are` for `were`: the sentence was already broken).
- 0.6B, French: `Quel genre de yaourts` → `yaourt`; `S'il vous plait, gardez ma place` →
  `garder`. Grammar set: `les cordon … bien serrés` → `serré` (after the injected `cordon`).
- 1.7B, English: `The world needs more affections` → `affection` (three rows).
- 1.7B, French: `un coupe de fil` → `coup` (the source sentence is wrong; the model is right),
  `le temps passé` → `passer`, `pas d'ordinateurs` → `d'ordinateur`, `romans de détectives` →
  `détective` (four rows), `Ne soyez pas si humbles` → `humble`. Most are defensible readings,
  which is exactly why they are dangerous: the user wrote the other one.

**English is not at 0 any more.** One place in 5,287 words, from the least reliable kind:
`VerbForm` is 21 right, 4 wrong on the test half (two of the four are the bench's own noise,
`look` → `looks`). Replayed from the test log, so *not* a held-out choice: `margin_verb_form` 5
instead of 3 gives 0 English false changes and drops `en-participle` from 58 % to 27 %. The
dev half showed 26 right, 0 wrong at 3, which is why 3 is the shipped value. `Number`, the
largest new kind, made no wrong change on either half (dev 78 / 0, test 84 / 0).

**The user's own writing** (`data/eval-private/clean_user.txt`, counts only, nothing copied):
not measured. The file holds only its header comments today (no sentence), so the run read 0
words. `sent-eval --clean-file data\eval-private\clean_user.txt` is ready for the day it has
text; it prints counts and never the text. This remains the missing test (M3 §5).

## 6. Latency and cost (this PC: 8 threads, AVX-512 kernels; Radeon RX 7900 XT)

Full test half, CPU build:

| | Asked at | Tokens per look | p50 | p90 | p99 | Mean over all word boundaries |
|---|---|---|---|---|---|---|
| Before (M3) | 10.5 % of boundaries | 11.3 | 47 ms | 72 ms | 116 ms | 5.4 ms |
| 0.6B, families + line | 36.5 % | 15.8 | 70 ms | 118 ms | 180 ms | 27.5 ms |
| 1.7B, same | 36.5 % | 15.8 | 170 ms | 283 ms | 427 ms | 65.5 ms |

So the grammar side costs five times the model work of M3: three and a half times more looks,
each 40 % bigger. It stays off the typing path (own thread, below normal priority), and a fix
arrives about 0.1 s later than before; while the user types fast the thread is busy most of the
time (27 ms of 8 threads per word).

CPU against Vulkan (`spikes/bench/dl/llama-vulkan/bin`, same b12774; the grammar set's test
half, 370 rows; the GPU was idle, no game running):

| Model | Build | p50 | p90 | p99 | max | Mean per word boundary | Whole run |
|---|---|---|---|---|---|---|---|
| 0.6B | CPU | 62.6 ms | 103.7 ms | 165.1 ms | 261 ms | 26.0 ms | 71 s |
| 0.6B | **Vulkan** | **14.5 ms** | **28.4 ms** | **45.1 ms** | 619 ms | 7.2 ms | 20 s |
| 1.7B | CPU | 158.3 ms | 265.4 ms | 421.1 ms | 659 ms | 66.1 ms | 181 s |
| 1.7B | **Vulkan** | **25.0 ms** | **47.7 ms** | **74.7 ms** | 92 ms | 11.0 ms | 30 s |
| 0.6B | Vulkan folder, `--gpu-layers 0` | 89.8 ms | 280.2 ms | 396.1 ms | 714 ms | 58.9 ms | 161 s |

The GPU is 4.3 times faster for the small model and 6.3 times for the large one: **the 1.7B on
the GPU is faster than the 0.6B on the CPU.** The decisions are the same within rounding (0.6B:
221 right changes on the CPU, 221 on the GPU, two borderline words moved each way; the same
2 false changes). The one 619 ms pass is the first of the run (pipelines being built). The
last row says the Vulkan folder is not a good CPU build: with no layer on the GPU it is
slower than the CPU folder (not looked into).

Not measured: the same runs while a game holds the GPU (the user's usual case), the video
memory taken (the files are 0.64 and 1.8 GB), how long the first load takes on a cold driver
cache, and what a Vulkan device loss does to `llama.dll` inside the app's process.

How the GPU is chosen: nothing in the code picks it. `Llama::load` loads every backend found
in the DLL folder, and llama.cpp's default gives all layers to a GPU backend when one is
there. `LlamaConfig::gpu_layers = Some(0)` (bench: `--gpu-layers 0`) keeps the CPU with the
Vulkan folder. The app is unchanged: it loads `sentence\` beside the exe or the bench's
`llama-cpu\bin`, so it runs on the CPU.

## 7. What works and what does not

Works:
- **English number**, both ways (`three day`, `a meetings`, `the people is`, `Tom like`): 85 %
  and 61 %, no wrong `Number` change in 162.
- **The engine's wrong form** for a typo (`verifies` → `verify`).
- **French verb persons and the silent plural**, and with the line before the text French is
  now safer than it was in M3 with the table alone (0.29 against 0.88 false changes per 1,000).
- **The M3 kinds got better for free** from the line: a / à 56 → 76 %.

Does not work, or not yet:
- **Tense.** Nothing in the bench shows the model repairing `yesterday I walk` reliably (2 test
  rows; by hand +4.7, under the 6 it needs). A past marker five words back is weak evidence
  for a 0.6B model, and the present is often right too.
- **Agreement at a distance, a third missed**: `Landing safely on the surface of Mars are
  dangerous`. The subject is far and the nearest noun misleads the model as it misleads people.
- **The error is on the other word.** `The dogs barks`: the rule of §2 keeps `dogs`, and the
  model then prefers `barks` to `bark` after `The dogs` (−3.3). Nothing happens: safe, not fixed.
- **French gender**: offered, but at a margin of 9 it fires 5 times in the test half. It is
  there for the clear cases (`une petit maison`); `elle est allé` → `allée` is fixed 71 % of the
  time because the subject is next to it.
- **Sentence starts** get no family (and the M3 doc already said first words are weaker).
- **Cost**: 36 % of boundaries. The cheap signal used is "the word has other forms at all",
  which is true of most nouns and verbs. A cheaper gate (the engine's bigram model, as a
  first filter) was not tried.
- **Lexicon noise**: without part of speech, `her` gets `hers` and `herring`, `near` gets
  `nearing`. The model refuses them (−13, −23); they cost a pass each.

## 8. Recommendation

1. **Ship the grammar side for English with Qwen3-0.6B**: `Number`, `VerbForm`, a / an and the
   line before the text, as `Config::default()` has them. Know the one English false change
   above; if 0 matters more than `has finish`, set `margin_verb_form` to 5 (not held-out).
2. **French stays opt-in** (the existing switch), now with families and a better record than
   M3's French: 2 false changes in 6,803 words against 6, verb persons 64 %, a / à 76 %.
3. **Qwen3-1.7B: not as the default.** It adds nothing in English (85 / 61 / 58 % against
   83 / 61 / 61 %), costs 2.4 times the time on the CPU (170 ms median, 65 ms per word typed)
   and a 1.8 GB file against 0.64 (memory: about 0.8 GB for the small one; the large one was not
   measured, expect a little over 2 GB). Where it is clearly
   better is French (verb persons 64 → 85 %, a / à 76 → 86 %, être participles 71 → 86 %), and
   there it also changed more clean words (8 in 6,803 against 2), several of them defensible.
   A user who writes mostly French and has the GPU free could drop it in `sentence\` with the
   Vulkan DLLs; the same margins apply.
4. **Vulkan: keep the CPU as the default.** The numbers are very good (14.5 ms median, and
   the 1.7B at 25 ms), but they were taken with the GPU idle, and this user's GPU is busy
   exactly when a second process should stay out of its way. Before the app offers it: measure
   under a running game, and give the app a setting (GPU off by default) rather than letting
   the DLL folder decide. The code path exists (`LlamaConfig::gpu_layers`).

## 9. Files

| File | What |
|---|---|
| `crates/sentence/src/family.rs` | new: `FAMILIES` (the table), `Families::english` / `french`, the form rules; 8 unit tests |
| `crates/sentence/src/confusion.rs` | 5 new `Kind`s, `Kind::is_family` |
| `crates/sentence/src/candidates.rs` | families and a / an in `propose`; `CandidateParams::family_*`, `article` |
| `crates/sentence/src/review.rs` | `decide_split` (own-word rule, tense penalty), the preambles, `Look::own`, new `Config` knobs |
| `crates/sentence/src/llm.rs` | `LlamaConfig::gpu_layers`, `verbose` |
| `crates/sentence/src/inject.rs` | `grammar_sites`, 9 new `ErrorType`s, 2 tests |
| `crates/sentence/src/bin/sent-eval.rs` | the grammar set, `--suite`, `--forms`, `--clean-file`, preamble and GPU options, changes by kind |
| `crates/sentence/tests/with_data.rs` | 12 tests (3 new: families, a / an, French) |
| `data/eval/grammar_en.tsv`, `grammar_fr.tsv` | the set (three columns: the engine's `eval` reads no row of them) |
| `docs/APP.md` §12, `docs/research/M3-sentence.md` | a paragraph each |

The app (`crates/app/src/second_look.rs`) is untouched: it builds `Config::default()` and sets
`candidates.french`, so it gets all of the above the next time it is built.
