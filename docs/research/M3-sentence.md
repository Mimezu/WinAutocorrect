# M3 — the sentence model ("second look")

Date: 2026-12-06. Crate: `crates/sentence` (library + the bench `sent-eval`). Test set:
`data/eval/sentence_{en,fr}.tsv`. Nothing in `crates/engine` or `crates/app` was changed.

**Later the same day: docs/research/M3b-grammar.md** added the grammar side (the other forms of a
word as alternatives: dog / dogs, walk / walked, petit / petite, mange / mangent), a line of text
the model reads first, and new numbers for every row below (French homophones 56 % → 76 %,
French false changes 0.88 → 0.29 per 1,000, English 0 → 0.38). The design and the tables of this
file stand; where M3b changed a value it says so there.

What it is: the engine decides each word alone when Space is pressed, with one word of context.
The second look re-reads a word a moment later, once the two next words exist, and lets a local
language model (Qwen3-0.6B Q8 through llama.cpp) choose between the word as typed and a short
list of alternatives. It repairs what the engine cannot see: `tha` (that / than / the), their /
there, your / you're, its / it's, `it start to work`, French a / à and -er / -é.

Result in one line (held-out half of the set, this PC, CPU): English confusions 94 % fixed,
agreement 89 %, keyboard slips +11 to +12 points over the engine alone, 0 false changes in 5,287
clean English words; French homophones 56 % and -er / -é 79 %, at 0.88 false changes per 1,000
clean French words (too many: see §6); 0 of 263 capitalised mid-sentence words touched; 49–60 ms
median per decision (the PC was shared with other builds), asked at 11 % of word boundaries.

## 1. Design

| Step | File | Work |
|---|---|---|
| Which word | `review.rs` (`due`) | After each boundary: the word that now has `lag` = 2 words after it. When the sentence ends (`. ! ? …`, newline) or the user pauses (`flush`), the last words too. Each word is looked at once |
| Never | `candidates.rs` | A word with a capital where no sentence starts (a name). ALL-CAPS, inner capitals. Any engine gate (password / code / URL fields, digits, symbols, quotes, after a title, the user's words, session, app and window words), read from `Engine::explain`. Only three gates still let *table* alternatives through: two-letter words (`to`, `a`, `on`), contractions (`it's`), corpus words (`dont`). A word the engine itself changes is the engine's |
| Alternatives | `candidates.rs`, `confusion.rs` | 1. The table (below). 2. Verb agreement after a subject pronoun. 3. French -er / -é. 4. The engine's own spelling candidates for an unknown lowercase word it left alone (top 4 by gain, protection < 0.5). 5. For a rare short known word (< 1.5 per million, ≤ 4 letters: `tha`), and for an unknown word whose only engine candidates are accent readings (`neve` → `névé`), the frequent words one edit away, looked up in the engine's lexicon |
| Score | `llm.rs` | Each alternative is a variant of the text: the word and the words after it (to the caret, at most 3, not past the sentence). Score = Σ ln P(token) over those tokens, given the text before the word (from a sentence start, ≤ 600 characters back) |
| Decide | `review.rs` (`decide`) | `adj = score − keyboard cost` (the engine's alignment cost; 0 for table alternatives). The best must beat the typed text by the margin of its kind (+ 8 × the engine's protection score for spelling), and beat the next alternative by the runner-up margin. Otherwise nothing happens |
| Output | `review.rs` | `Vec<Fix { word_index, from, to, margin, kind, start, end }>`, in text order. Fixes made in the same call are visible to the words after them. The typed capital and apostrophe style are kept (`Their` → `There`, `it’s` stays `’`) |

**The table** (`confusion.rs`, one constant `TABLE`, one entry per line):

| Line | Meaning | Shipped |
|---|---|---|
| `set` | every member is an alternative to the others | their / there / they're, your / you're, its / it's, to / too / two, than / then, that / than, lose / loose, affect / effect; French a / à, ou / où, ces / ses, et / est, son / sont, on / ont |
| `fix` | one way, typed → intended | im, ive, dont, cant, wont, doesnt, didnt, isnt, wasnt, arent, couldnt, wouldnt, shouldnt, havent, hasnt, youre, theyre, thats, whats |
| `subj3`, `subjn`, `agree`, `noagree` | he / she / it take the -s form, I / you / we / they the bare form; irregular pairs (do / does, have / has, don't / doesn't, go / goes); words that never take or lose an -s (modals, adverbs, pronouns, `put`, `cost`…) | |
| `keep` | a word left alone after given words | `a`, `est` after il / elle / on / qui / ce…; `ont`, `sont` after ils / elles / qui |

Language: the English lines apply when the engine's running P(French) ≤ 0.4, the French ones
when ≥ 0.6, none in between.

**Thresholds** (`Config::default()`, natural-log units; set on the dev half, §5):

| Knob | Value | |
|---|---|---|
| `lag` / `max_right` | 2 / 3 | words after the word before it is looked at / scored with it |
| `margin_set` | 5.0 | 150:1 |
| `margin_agreement` | 3.5 | |
| `margin_participle` | 4.0 | |
| `margin_apostrophe` | 3.0 | (the engine now fixes these itself; kept for forms it gates) |
| `margin_spelling` + `k_protect` | 8.0 + 8 × protect | the typed non-word scores badly whatever was meant, so the lead over it says little |
| `margin_rare` | 6.0 (8.2 since 2026-12-13, APP §12) | |
| `runner_up` / `runner_up_spelling` | 1.5 / 3.0 | lead over the next alternative |
| `max_protect` | 0.5 | no spelling candidate above this protection |

## 2. The model backend: `llama.dll`, not `llama-cpp-2`

The task said `llama-cpp-2` 0.1.161. It cannot be built on this PC: its sys crate runs bindgen at
build time and there is no `libclang.dll` (M0-bench §5; `where /R` over C:, D:, E:, H: found none;
`spikes/bench/llm-rs` never compiled, its `target` holds only the failed build script). So
`llm.rs` loads the prebuilt **`llama.dll` of llama.cpp b12774** (the binaries M0 measured, in
`spikes/bench/dl/llama-cpu/bin`) with `LoadLibraryExW` and calls 25 C functions directly. No C++
build, no new dependency (the crate depends on `engine` only), and it runs the AVX-512 kernels
(`ggml-cpu-zen4.dll`), which a default `llama-cpp-2` build would not (M0-bench §5).

How the missing header is made safe:
- The two parameter structs are passed as 1,024-byte blocks filled by the library's own
  `*_default_params`; only `n_ctx`, `n_batch`, `n_ubatch`, `n_seq_max` (offsets 0–12, unchanged
  for years) and `kv_unified` are written. `kv_unified` is found by the default values of the six
  booleans, not by a fixed offset (the block of b12774 does not match the header vendored by the
  crate there).
- `Llama::load` reads everything back (`llama_n_ctx`, `llama_n_batch`, `llama_n_seq_max`,
  `llama_n_ctx_seq`) and refuses to run on a mismatch; without `kv_unified` it falls back to one
  pass per variant. Threads go through `llama_set_n_threads`.
- Everything unsafe is in that one file, behind the trait `Lm` (`tokenize`, `score`,
  `start_token`). Moving to `llama-cpp-2` once it ships pre-generated bindings (upstream PR #1111)
  means writing one more `impl Lm`, about 150 lines.

**One pass per decision.** Sequence 0 holds the text before the word; it is kept between calls
and only the tokens that changed are decoded. Each variant is a sequence of its own that shares
those cells (`llama_memory_seq_cp`, unified KV), and the new prefix tokens ride in the same batch,
assigned to all sequences. After the pass the variant sequences are removed
(`llama_memory_seq_rm`). The batched and the one-pass-per-variant paths give identical scores
(checked to 0.01).

Measured cost of a pass (8 threads, 20–60 tokens cached): **≈ 16 ms + 1.5–2 ms per token**, of
which ≈ 0.7 ms per token whose logits are read (the 152k-row output layer). 1 variant of 5 tokens
20 ms, 2 → 32 ms, 3 → 38 ms, 5 → 54 ms; one pass per variant: 104 ms for 5. Turning logits into
log-probabilities costs 0.2 ms per position (a vectorised exp; the library call took 0.5 ms).
Model load 160–300 ms warm. M0's "16–20 ms for 1–4 new tokens" holds for one variant; a decision
needs the typed text plus 1–4 alternatives, each with its right context.

## 3. The bench

`sent-eval --build` makes the set from the public files only (`clean_en.txt`, `clean_fr.txt`,
and the context sentences of `typos_en.tsv` / `typos_fr.tsv`; never `data/eval-private`):
2,095 sentences (763 EN, 1,332 FR), each once untouched, plus up to 150 rows per error type with
one error at a known word. Errors: `slip-long` / `slip-short` (a neighbouring key, two letters
swapped, one dropped or doubled, in words of ≥ 5 / 3–4 letters), `extra-key` (to → tyo),
`confusion`, `apostrophe`, `agreement`, `fr-homophone`, `fr-participle`. Slips that give a real
word are not kept; a capitalised word inside a sentence is never a test word. 3,736 rows.
Sentences are Tatoeba's (CC BY 2.0 FR): `data/eval/sentence_ATTRIBUTION.md`.

File format: `tags<TAB>typed<TAB>clean`, three columns on purpose: the engine's `eval` reads
every `*.tsv` in `data/eval` but skips rows of fewer than four fields, so it lists the two files
with 0 rows and its numbers do not move.

Each sentence is on one side of a dev / test split (by sentence, so a sentence and its error rows
never straddle it). Thresholds were set on dev; the numbers below are the test half.

The run types each sentence word by word as the app would: `Engine::decide` at every boundary
(its change is applied), then `Reviewer::review` on the text so far, `flush` at the last word.
"Clean words" are all words except the injected one, in every row.

```
cargo build --release -p sentence
target\release\sent-eval --build                      # rewrite data/eval/sentence_*.tsv
target\release\sent-eval                              # test half; --split dev|all
target\release\sent-eval --no-llm                     # the engine alone
target\release\sent-eval --explain "it doesn't feel tha good."   # every look, with scores
#   --lang en|fr  --type confusion  --set margin_set=6  --log looks.tsv  --dump-false 40  --dump-misses 40
```

## 4. Numbers (test half, 1,867 rows, 12,910 word boundaries, 76–90 s)

| Lang | Error type | Rows | Engine alone | + second look | Total | Wrong fix (engine / second look) |
|---|---|---|---|---|---|---|
| en | confusion (their / there…) | 79 | 0 % | +94 % | **93.7 %** | 0 / 0 |
| en | agreement (it start) | 83 | 0 % | +89 % | **89.2 %** | 0 / 0 |
| en | apostrophe (dont) | 65 | 100 % | | 100 % | 0 / 0 |
| en | extra-key (tyo) | 75 | 84 % | +11 % | **94.7 %** | 2 / 0 |
| en | slip-long | 68 | 85 % | +12 % | **97.1 %** | 0 / 0 |
| en | slip-short | 72 | 79 % | +12 % | **91.7 %** | 0 / 0 |
| fr | fr-homophone (a / à…) | 71 | 0 % | +56 % | **56.3 %** | 0 / 0 |
| fr | fr-participle (-er / -é) | 80 | 0 % | +79 % | **78.8 %** | 0 / 0 |
| fr | extra-key | 74 | 77 % | +9 % | **86.5 %** | 2 / 0 |
| fr | slip-long | 84 | 85 % | +4 % | **88.1 %** | 2 / 1 |
| fr | slip-short | 69 | 77 % | +12 % | **88.4 %** | 1 / 0 |

| | |
|---|---|
| False changes by the second look, English | **0 of 5,287** clean words |
| False changes by the second look, French | **6 of 6,803** (0.88 per 1,000): three places, each in two or three rows of the set |
| False changes, both | 0.50 per 1,000 (the engine alone on the same words: 0.25) |
| Words with a capital inside a sentence | 263, touched: **0** (by construction, and counted) |
| The engine had it right, the second look changed it | 0 |
| Boundaries where the model was asked | 10.9 % (1,406 of 12,910), 11.3 tokens per look |
| Latency per asked boundary | **p50 49–60 ms, p90 77–85 ms, p99 126–131 ms**, max 174–193 ms over two runs (other builds were running on the PC; a 300-row run at a quieter moment gave p50 44 ms) |
| Mean cost over all boundaries | 5.9–7.0 ms |

The apostrophe row is the engine's: its new contraction rule fixes them before the second look
sees them (the table's `fix` lines only matter for forms the engine gates).

**Right context** (dev half, measured with `margin_spelling` 10): one word after (`lag` 1): confusion 85 %, fr-homophone 44 %, p50
38 ms; two words (shipped): 89 %, 54 %, 48 ms; three: 90 %, 56 %, 53 ms.

**Stricter French** (`margin_set` 7, `margin_participle` 8; measured on the test half, so not a
held-out choice): 0 false changes in 6,803 words, fr-homophone 35 %, fr-participle 29 %.

**The spelling margin** (dev half, 86 spelling looks, lead 3.0): 10 + 8 × protect fixes 45 and
puts 3 wrong words; 8 + 8 × protect fixes 52 and puts 4. Shipped: 8, the highest tried value at which
`it doesn't feel tha good` is still fixed (by +0.3: a borderline case).

## 5. What works and what does not

Works:
- **English real-word confusions and agreement.** The model is sure and right: 94 % and 89 %
  with no false change. `it doesn't feel tha good` → `that` (+11 over the typed text; `the` +6.5,
  `than` +0.7): the user's own example, but it clears the spelling margin by only 0.3.
- **Slips the engine left for doubt.** `neve` → `never`, short words with two candidates
  (`tyo`-like cases the engine now mostly takes itself). +11 to +12 points in English.
- **The never-touch rules.** They are structural (no candidate is generated), not thresholds.

Does not work, or not yet:
- **French is weaker and less safe.** Qwen3-0.6B accepts `j'ai augmenter`, `Le dîner et prêt`.
  The false changes are all French: `Et si ce que…` → `Est`, `Elle a gardé les cordons…` →
  `garder`, `Tu as cherché après elles` → `chercher`; on dev `Ses mains étaient bleues` → `Ces`
  (undecidable in one sentence). Without the `keep` lines, `Il a plu` → `Il à plu` at up to +11.
- **A wrong word for a non-word** (by the second look: 1 on the test half, 4 on dev: `retentt` →
  `restent`, `szkied` → `skies`, `crachze` → `cache`, `pls` → `pas`, `biit` → `but`): the intended word was not among the candidates, and the model liked
  another. The 8 + 3 margins keep it rare, at the price of leaving `tere` (there / here) and
  `startd` (started / starts) alone.
- **Candidates are the limit for short words.** The engine offers nothing for two-letter
  non-words (`yu`, `fo`, `qe`: gate `Short`), never a two-letter target (`ikn` → `in`, `bne` →
  `be`), and only accent readings in French text.
- **Agreement sees one pattern**: pronoun + verb, adjacent. `the dogs barks`, `it never start`
  and French agreement (`les enfant`) are out of reach of a candidate table. (Now offered as
  inflection families: M3b-grammar.md.)
- **The first word of a text** has no left context; the first-word decisions were right 8 times
  in 10 on dev against 217 in 218 elsewhere.
- **Unknown lowercase words that are right** (slang, jargon) are the untested risk: the public
  sets have almost none, and a non-word always scores badly under the model. The protections
  are the engine's gates, `max_protect`, the 8-nat margin and the runner-up rule; the user's
  own writing (`data/eval-private/clean_user.txt`) is the test that is missing.
- **Latency is 49–60 ms, not 16–20.** Fine on a background thread at 11 % of boundaries; not for
  the typing path.

## 6. Recommended next step

**Ship order.** English kinds first (sets, agreement, spelling). French homophones and -er / -é
as an opt-in at the strict margins (SPEC §5 already says a / à is opt-in at ≥ 100:1), until a
better French model or a rule layer exists.

**How the app should call it** (built 2026-12-06 as planned below, see docs/APP.md §12; the one
difference: the model thread reads each word once by an absolute mark instead of keeping only
the newest request blindly, and French is a setting, off by default):
1. One **model thread** owns the `Llama` and a `Reviewer`. The engine thread, after each word
   boundary it handled, posts `(window id, text before the caret, Env, sequence number)`. The
   model thread keeps only the newest request per window and runs `review(.., flush = false)`;
   a 300 ms pause posts the same text with `flush = true`.
2. It needs an `Engine` to read (`explain` is `&self`). Simplest: its own `Engine` over the same
   mapped `DataSet` (0.3 ms to map, pages shared), with the personal model mirrored: see §7.
3. A `Fix` goes back to the engine thread, which applies it **only if** the caret has not moved
   (no arrow, click or focus change since the request), the text from the fixed word to the caret
   is still what was reviewed, and the word was not reverted or retyped by the user. Applying is
   the engine's replace path: Backspace to the word start and retype the tail (≤ 3 words), inside
   the same hold-and-replay window as a normal correction; Tier 1 fields can replace the range.
4. One Backspace right after restores the typed text, and `on_revert(from, to)` suppresses the
   pair for the session, exactly as for an engine correction. A fix is logged with its kind and
   margin for the Recent corrections list.
5. Off wherever the engine is off, and in game chat until measured there.

**Ghost text reuses the same loaded model.** Sequence 0 already holds the text before the caret,
updated at every boundary. A suggestion is another sequence sharing those cells: the n-gram
draft's tokens are scored in one pass exactly as a variant is (M0: 21 ms for 4 tokens), or
decoded greedily token by token (≈ 16 ms each). So `Lm` gains one method (`next`: the top tokens
after the prefix) and the 0.8 GB of model memory, the KV cache and the prefix updates are paid
once for both features. The two never run at the same instant: review at a boundary, ghost text
after the pause.

**Before that:** run `sent-eval`'s reviewer over `data/eval-private/clean_user.txt` (false
changes on the user's real text); try Q4_K_M (M0 expects ~10 ms per pass instead of 16) and the
Vulkan build (5× faster); build `llama-cpp-2` once a libclang or the next crate version is there.

## 7. What the engine's API lacks (written down, not edited)

1. **Candidates without the decision filters**: for a known word, for a ≤ 2-letter word, with
   short targets, and without the accent-only rule in French text. Today `candidates.rs` fills
   the gap with its own one-edit neighbours looked up in `engine.data().lexicon` (≤ 4 per word).
   A `Engine::candidates(&Context, limit) -> Vec<(word, dist, cost, fpm)>` would replace that.
2. **The keyboard cost per candidate in `Trace`** (`candidates` carries `gain`, which mixes the
   bigram model in). The crate rebuilds a `KeyboardModel` from `engine.params()` and aligns again.
3. **A shareable personal model** (or `Engine: Sync` behind a read lock), so a second `Engine` on
   the model thread sees the user's words, session lexicon and reverts.
4. **A part-of-speech or verb flag in the lexicon** would let the agreement rule stop proposing
   `rights` after `it` (the model refuses it, at the price of a pass).
5. `Trace` could say when the decision was a casing-only change (today: compare the folded texts).

## 8. Files

| File | What |
|---|---|
| `crates/sentence/src/confusion.rs` | the table, its parser, the -s and -er / -é rules |
| `crates/sentence/src/candidates.rs` | alternatives per word; the only reader of the engine |
| `crates/sentence/src/llm.rs` | `Lm`, `Llama` (the DLL), `log_prob` |
| `crates/sentence/src/review.rs` | `Reviewer`, `Config`, `Fix`, `decide`, `due` |
| `crates/sentence/src/words.rs` | word spans, shapes, recasing |
| `crates/sentence/src/inject.rs` | error injection for the test set |
| `crates/sentence/src/bin/sent-eval.rs` | the bench |
| `crates/sentence/tests/with_data.rs` | the reviewer over the real engine data and a scripted model (9 tests; 35 unit tests in the modules) |
| `data/eval/sentence_en.tsv`, `sentence_fr.tsv`, `sentence_ATTRIBUTION.md` | the set |

The backend is Windows-only (`LoadLibraryExW`); the rest of the crate is pure Rust.
