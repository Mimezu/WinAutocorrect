# Speed plan: Deckard's principles applied to WinAutocorrect (2026-12-14)

Sources:
- An analysis of github.com/timsoret/deckard-ffmpeg.
- Two measured profiles of this app, taken at BelowNormal priority on the Ryzen 9800X3D:
  - the typing path: 369k keystrokes and 83.6k words of public eval text, typed letter by letter;
  - the AI second look: the full web set, on CPU and Vulkan.

Every number below was measured unless it is marked *estimate*.

## What Deckard teaches

Deckard is a patched FFmpeg for a video player. Its 33x (opening a 4K file in 3 ms instead of
106 ms) is not clever code. It is **work never done**: the file's properties are read from its
headers instead of decoding a frame to learn them. The rest follows the same pattern:

- AV1 seeks decode 6 frames instead of 164, because frames nobody will see are dropped.
- Tables and buffers are kept across seeks instead of rebuilt.
- Indexes are read in bulk instead of one item per call.
- Nothing sleeps on Windows' 15 ms timer.
- SIMD is used only where the profiler points.

Its method:
- It optimises the moments the user feels.
- It measures each stage with medians and p95.
- An output hash must stay identical, or the change is refused.
- Every fast path keeps the slow path as a fallback.

## Where WinAutocorrect spends today

| Path | Cost now | Wasted share |
|---|---|---|
| Engine, per word (letter-by-letter decisions) | 84 µs mean, 593 µs p99 | **95%**: only the decision at the last letter is ever used |
| Next-word suggestions, per key | 38 µs; 41.5 ms and 16 MB on the very first key | rebuilt on every key, allocates up to 192 strings |
| Keyboard hook, per key | 20–38 µs | about 95% of it is decoding the key |
| Page reads of the text around the cursor (UI Automation) | about 17 cross-process reads per correction made | most of them |
| Hook self-check | reinstalls the hook every 30 s (998 times in one log) | a bug: the check "misses" when nothing is wrong |
| AI looks | 10,020 looks for 178 changes | **98% change nothing**; `to` alone: 2,062 looks, 4 fixes |
| AI predictions | **80% of all model time** | the 2-word pass runs on 28% of predictions and is used on 3.9% |
| Data in memory | 163 MB resident | hash tables 42–58% full; about 21–27 B per bigram |
| AI memory | compute buffer 307 MiB (RAM or VRAM) | sized for 512 output rows; looks use at most 43 tokens |
| Cold start after a game or reboot | *estimate*: 10–100 ms per unknown word (300–1,700 page faults) | random reads spread over 170 MB |

The app is not slow to the user today: a correction is decided in about 30 µs. The waste is
in CPU, battery, RAM, VRAM and download size, and in the first seconds after a game or
reboot. That is the budget a better model could use instead.

## The breakthroughs, ranked

### 1. Decide a word once, not on every letter (engine: ~25x less CPU per word)

**Deckard rule:** don't compute what nobody consumes.

**What changes:**
- While a word is being typed, run only a cheap tier: is the prefix known, are there accents
  or one-letter slips. *Estimate*: 3–5 µs.
- Run the full search once, at the space. The existing hold-and-replay already covers the few
  microseconds this takes.
- From 7 letters on, the SymSpell deletion keys stop changing, so the hit list can be kept
  for the word instead of rebuilt.

**Gain:** per word 84 µs mean down to about 3 µs (*estimate*), with no change in decisions.
**Gate:** the word and sentence evals must give identical output.

### 2. Ask the AI only when it might change something (AI looks: 3–6x less)

**Deckard rule:** answer "is it worth decoding?" from the headers.

**What changes:** two free pre-filters, measured on the web set.
- The engine's own word-pair model: skipping looks where no candidate comes within 4 of the
  typed word skips **60%** of looks and loses **0** of 157 right fixes.
- The AI's own reading of the text before the word, already computed by the prediction pass
  two words earlier: skipping full looks whose lead is below −3 skips **83%** and loses **0**.

**Caveat:** both thresholds were found on the web set, so they must be confirmed on the held
and private sets before shipping.

### 3. Predictions: keep what was computed (AI: about 2x less model time)

**Deckard rule:** keep state across resets when nothing really changed.

**What changes:**
- Gate the second-word pass harder. It costs 24% of prediction time and is useful in 3.9% of
  cases.
- Keep the top-32 list while the next word is typed and filter it by the letters typed. Today
  it is thrown away at the first letter.
- Fold the prediction into the look's own pass when there is one (one pass instead of two).

### 4. Compact data that fits in cache (163 MB down to about 40 MB, download 47 down to about 15 MB)

**Deckard rule:** layout and bulk reads beat per-item calls.

**What changes:**
- **Word-pair models:** 4 bytes per pair (word id plus a 12-bit count) in per-word lists,
  instead of 21–27 bytes in half-empty hash tables. 116 MB down to about 18 MB.
- **SymSpell:** fingerprints at 85% fill, and delta-coded ids. 36 MB down to about 14 MB.
- **Accents:** the accent index becomes an FST. 3.3 MB down to 0.5 MB.

**Then:** pre-read the whole 40 MB at start (a few ms). The first correction after a game or a
reboot stops touching the disk.

**Caveat:** this is a new data format (v3). An app version and a data release ship together,
and old apps keep the old files.

### 5. Precomputed suggestions (suggestions per key: about 10x less, no first-key stall)

**What changes:** a mapped table of top completions per prefix, reranked by context. No
per-key allocations, no 2,000-entry scans, and no 41.5 ms or 16 MB build on the first key.

### 6. Quick wins with no change in behaviour (hours, not days)

- **Hook self-check bug:** probe only after real key events, and find why it reports "missed"
  when the hook works.
- **AI compute buffer** (`n_ubatch` 512 down to 64): **about −260 MB** of RAM or VRAM
  (*estimate*).
- **Log-softmax:** it costs 0.47 ms per row, not the 0.05 ms the code comment claims. Fixing
  its vectorisation saves about 3 ms per look.
- **Vulkan:** keep each pass at 8 tokens or fewer. Above that a look jumps from 7 to 16 ms.
  p90 drops from 17.6 to about 9 ms (*estimate*).
- **Shared work:** the language analysis runs once per word and is shared with suggestions.
  Page reads happen once per word, not once per arm.

### 7. Spend the savings on accuracy (the "better" part)

**The AI model's per-pass cost:**
- On the CPU it is the model's size divided by memory bandwidth: a 14 ms floor for the 604 MB
  Q8 model.
- A Q4 version measured 1.6x faster on the CPU, at 17 false changes against 13. It was made
  from the Q8 file; one made from the original weights should be closer to Q8.

**Once 1–3 cut model calls by 4–6x:**
- The same budget could run a better model, such as Qwen3-1.7B at about 3x the per-pass cost.
- Or the AI check could run on every machine, even CPU-only ones, without being noticed.

That is the real trade: speed buys accuracy.

## How to do it: Deckard's method

0. **First, a bench with a correctness gate.** Turn the agents' scratch benchmarks into a
   project tool:
   - it reports per-stage medians and p95 over the public eval text, typed key by key;
   - it records an output hash: every correction and suggestion on the eval sets;
   - an optimisation that changes the hash is refused unless the change is intended and
     measured.

**Phases:**

| Phase | What | Risk |
|---|---|---|
| A | 0, then 6 | low |
| B | 1, 3, 5 | medium; decisions must stay identical |
| C | 2 | medium; confirm on held and private sets |
| D | 4 (data format v3) | high; needs a coordinated app and data release |
| E | 7 | needs a model download, and your OK first |

## Outcomes (2026-12-14)

The gate: `type-bench` (crates/app/src/bin/type-bench.rs) types every line of the eval sets key
by key through the real typing machine and hashes every correction and every suggestion.
Public sets with suggestions: `37571035…`; private sets: `27608ae4…`. Every engine change below
left both hashes unchanged. The AI changes were checked with `sent-eval` on web, web-private
and the test split: same scores, same changes per kind.

**Done, output identical (A/B on the same machine, same load, public sets, 653,458 keys):**

| | before | after |
|---|---|---|
| typing, per key, mean | 25.8 µs | 16.7 µs (−35%) |
| typing, per key, p99 | 414 µs | 256 µs (−38%) |
| suggestion, per call, mean | 46.6 µs | 27.7 µs (−40%) |
| suggestion, per call, p99 | 218 µs | 148 µs (−32%) |

Where the time went first (stage timers, since removed): 87% of a decision was building the
candidates; of that, the keyboard alignment 4.8 s, the bigram scores 2.2 s and SymSpell's
verification 2.5 s out of 15 s.
- **Keyboard alignment** (`keyboard.rs`): each character is looked up once per word (case,
  accent, key, shift pair, insert cost), not once per cell. Same sums in the same order; a
  test checks the bits against the plain version on 3 layouts × 2,116 pairs.
- **Bigram scores** (`correct.rs`): the language mix and the next word's own score are worked
  out once per word, not once per candidate (about 72 candidates per word).
- **SymSpell verification** (`symspell.rs`, `token.rs`): a bit-parallel OSA distance (Hyyrö
  2003) over the form as stored, without decoding it into a buffer. Tested against the plain
  DP on every short word over a small alphabet and on 3,000 random long pairs, at each cut-off.
- **Pair counts** (`personal.rs`): a two-level map, so a lookup by `&str` no longer allocates
  two Strings per candidate once a user has more than 32 learned pairs (the bench starts with
  none, so the app gains more than the table shows).
- **Suggestions** (`predict.rs`): the accent-folded prefix test compares char by char instead
  of building a folded copy of every bucket word; the bucket words sit side by side in one
  block; only the suggestions likely enough to show are cased.
- **Log-softmax** (`llm.rs`): branch-free with AVX2 dispatch, bit-identical, 0.29 → 0.12 ms a row.
- **AI compute buffer**: `n_ubatch` 512 → 64. Same decisions on all three suites.
- **Hook self-check**: probes only when there was input since the last one (a locked PC
  reported "missed" probes and reinstalled the hook a thousand times a day).

**AI pre-filter (phase C), done:** the engine's word-pair screen at −4, where looks with a
grammar candidate are always asked. Same fixes and false changes on web, web-private, the test
split and the dev split; looks on web text 10,020 → 5,429 (model time per boundary 8.9 →
3.7 ms; private web 7.0 → 3.5 ms; the grammar sets 18.5 → 16.0 ms). Rejected on the way:
−4 for every kind lost one agreement fix on the private set; −2 lost two fixes on web.

**Tried and dropped:**
- **Deciding once per word (breakthrough 1).** It worked and kept the hash (Machine::key mean
  19.7 → 4.4 µs), but the hook arms on the decision: deciding late turned 59k arms into 145k,
  and every arm asks UI Automation for the text (1–50 ms). Deckard's own rule says a skip must
  not trigger expensive work downstream, so it was reverted. The engine got faster inside the
  decision instead.
- **Vulkan passes of 8 tokens or fewer.** The measured grid gains only for 9–16 token passes
  and loses above 32 (5 passes of 8 cost more than one of 41), and a split changes the GPU's
  arithmetic, so decisions could move. Not done.
- **Second-word prediction gate.** It measured 4.1 ms with or without the second word. Nothing
  to win.

**Not done, your call:**
- **Data format v3 (phase D).** The "4 bytes per pair" layout rounds counts and uses
  fingerprints, which can move scores: that breaks "never less accuracy". A lossless layout
  (sorted followers per word, 8 bytes a pair) would about halve the 116 MB of word pairs but
  makes each lookup a short search instead of one probe, and it needs an app release and a
  data release together.
- **A bigger model (phase E).** `Qwen3-1.7B-Q8_0.gguf` from Hugging Face `Qwen/Qwen3-1.7B-GGUF`,
  1.83 GB, Apache-2.0, about 3x the per-pass cost of the 0.6B model. The screen saved about half
  the looks, so it fits part of that budget. Evaluated below.

## Phase E: Qwen3-1.7B, same settings (2026-12-14)

Run with the 0.6B model's margins, screen and prompts unchanged (`sent-eval --model`).

| set | sentences exactly right, 0.6B -> 1.7B | second-look false changes | model time per asked word, p50 |
|---|---|---|---|
| web (en) | 4289 -> 4291 | 13 -> 14 (not a source repair: 3 -> 7) | 46.8 -> 123.4 ms |
| web-private (en) | 4101 -> 4106 | 11 -> 15 (number: 3 -> 9 wrong) | 47.9 -> 124.6 ms |
| all/test (en+fr) | 2028 -> 2070 | 3 -> 10 (all French) | 57.9 -> 147.7 ms |
| all/dev (en+fr) | 2035 -> 2069 | 4 -> 4 | 56.5 -> 145.9 ms |

- The bigger model is clearly stronger on French grammar (accord 57 -> 70 right on test, 65 -> 82
  on dev; conjugation 54 -> 68 and 60 -> 70), and a little better on English spelling.
- It also makes more changes of its own on three sets of four, so as-is it breaks "never more
  false changes". On test, 5 of the 10 come from one source sentence repeated across rows
  ("romans de détectives" -> détective), and 2 ("passe un coupe de fil" -> coup) are real
  mistakes of the source text that it fixes; the rest are optional plural/singular changes.
- Replaying its logged decisions with raised margins: number +0.5 drops 8 false changes for
  7 fixes; accord +1.5 drops 6 for 22. The test-set accord changes do not show on dev, so
  tuning on dev and the public web set alone would not have caught them.
- Cost: about 2.6x the model time per check, about 1.2 GB more memory, and a 1.83 GB
  download for every user (a data release).

Decision (2026-12-14): keep the faster 0.6B model. A fair retune (margins set on dev + web,
checked once on test + private) remains the way back in if the French gains are ever worth
the speed and the download.
