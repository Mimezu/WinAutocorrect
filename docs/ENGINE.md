# ENGINE: the correction engine

What it is: the pure crate `crates/engine` that answers one question at every word boundary,
"should the word just typed change, and to what?" (SPEC §5, §6; research note 02 §10). It knows
English and French at once, fixes typos, missing accents and capitals, and refuses to touch a known
word's letters or anything that looks like a name. Zero Windows code: the resident app feeds it a
`Context` and injects the `Decision`.

Why this shape: a deterministic noisy-channel corrector behind a strict "leave it alone" gate is
sub-millisecond, explainable (every decision carries a reason and a trace), and tunable to near-zero
false corrections. The protection score and the personal model are where the design differs from a
phone keyboard (02 §0).

Status: `[built]` everything below; `[next]` the opt-in real-word accent pairs (a/à, ou/où),
trigrams, learned weights from the event log.

## 1. The contract

| | Type | What |
|---|---|---|
| In | `Context` | `before` (text before the word; only the last 300 chars are read), `typed`, `boundary` key, `layout`, `field` kind, `caps_lock`, `stats` (backspaces, longest pause), `window_words` (a `HashSet<u64>` of `token_hash`es: the window's visible words and the user's last ~500 words there), `app` key, `p_fr_prior` |
| Out | `Decision::Leave` or `Decision::Replace { text, kind, confidence, reason }` | `kind`: Rule, Typo, Accent, Caps, Split. `reason`: UserRule, SentenceStart, EnglishI, TwoCapitals, CapsLock, ForcedCasing, DictionaryCasing, AccentSkeleton, AccentCross, Distance1, Distance2, Distance3, DoubledLetter, MissingSpace |
| Per letter | `on_letter(&Context) -> Prepared`, `at_boundary(&Prepared, &Context)` | The decision is computed while the word is still being typed; the boundary is a hash compare (SPEC §4.2) |
| Learning | `on_session_start`, `on_correction`, `on_revert`, `on_word_typed`, `set_now` | See §6 |
| Why | `explain(&Context) -> (Decision, Trace)` | Gate, known, P(fr), protection, threshold, verdict, every candidate with its gain (the eval dumps and the UI's "why?") |

`decide` allocates only when it replaces (the output `String`). Candidates, deletes, alignments and
the word itself live in fixed stack arrays (`token::Chars` is `[char; 32]`; longer tokens are never
touched).

## 2. The pipeline at a boundary

| Step | Module | Work | Measured (9800X3D, game running) |
|---|---|---|---|
| 0 | `lib.rs` | Field gate (code, URL bar, password: nothing). Strip wrapping quotes and brackets. Split a French elision: `l'ecole` is `l'` + `ecole`, `L'` takes the capital | |
| 1 | `lang.rs` | Analyse `before`: sentence start (`. ! ? …`, newline, field start; not after `e.g.`, `Dr.`, initials, numbers, URLs, a colon), code (backticks, indented line), an opening quote, the previous token and its class (title, determiner, place preposition, number, elision), running P(fr) over the last 8 tokens (α = 0.5, seeded by the layout or the app's prior) | |
| 2 | `personal.rs` | `typed => intended` rules (exempt from everything); `Word!` forced casing (fires even for protected words) | |
| 3 | `caps.rs` | English `i`/`i'm`/… when P(fr) < 0.5; `THe` → `The`; `hELLO` → `Hello` while Caps Lock is on | |
| 4 | `gates.rs` | Shape gates of 02 §4.1: digits, `_ @ # / \ : +` and other symbols, inner `.` or `'`, internal capitals, ALL-CAPS, ≤ 2 letters (short known words and contractions still take a sentence capital). Context gates: code, quote, title before. Lexicon gates: user list, learned, session lexicon, app lexicon (and its topic group), window words, corpus-frequent words the dictionaries lack. A hyphenated compound of known words is a word | |
| 5 | `lexicon.rs` | `fst` lookup of the lowercase form. Known: cross-language accent (§3.4), else casing only: sentence capital, dictionary casing (`paris` → `Paris`, never for `fr_lower` words), done | p50 2 µs |
| 6 | `correct.rs` | Unknown: a word typed confidently twice this session is left. Candidates: accent skeleton (exclusive when P(fr) ≥ 0.2), doubled letters, SymSpell (distance 2 only for ≥ 5 letters, never for capitalised words; from 6 letters (`min_len_d3`) a word with nothing one or two edits away is also checked at distance 3 (the 2-delete index finds it through the prefix), and with nothing one edit away its distance 2 and 3 candidates get `bonus_long_letter` (0.6) per letter from 6, with a frequency floor of `min_fpm_long` (0.3 per million): long words with several slips), split words (lowercase only). Score each: `gain = λ·(ln P_lm − ln P_unknown) − edit cost` | p50 40 µs on typo files |
| 7 | `correct.rs` | Protection signals and `protect = logistic(Σ w·signal)` (§4). Decision: `gain > τ_base + k·protect`, plus the frequency, length, bigram and runner-up rules of 02 §2.3 | |
| 8 | `lib.rs` | Casing of the result: forced casing, dictionary casing, else the typed shape or the sentence capital | |
| | | **Whole call** | **p50 2.2 µs, p99 0.2–0.35 ms, max 1–2.7 ms (first touch of a mapped page)** |

Added 2026-12-06 (the Neon pass, reviewed):
- Only brackets, quotes and sentence punctuation are stripped around a word: `@teh`, `#teh`,
  `teh_` are left. `i`, two capitals and contractions are skipped inside quotes; `(i)` stays.
- French elisions typed without the apostrophe, when P(fr) ≥ 0.55: `cest` -> `c'est`, `jai`
  -> `j'ai` (14 forms, `Reason::Contraction`).

Added 2026-12-07:
- English contractions without the apostrophe whose bare form is no French word (`im`, `cant`,
  `wont`, `thats`…) are fixed unless P(fr) ≥ 0.85; the others (`dont`, `ive`) keep the 0.5
  limit. An app where French was typed starts each message leaning French (`p_fr_prior` 0.7),
  which turned `im` at the start of a message into `Im`. Right after the word `I` a contraction
  is always English (`I dont` -> `I don't`).
- `ill` -> `I'll` where only the pronoun fits: a sentence's first word, or after a comma or a
  word a new clause starts from (`ok`, `yeah`, `guess`, `hope`, `tomorrow`… `caps::subject_slot`).
  After `so`, `if`, `and`, `feel`, `was`… it stays: the second look decides with the words after
  it (`fix en ill I'll` in its table, and `ill` + a bare verb is `I'll` without asking the model:
  `review::ill_takes_verb`). Eval unchanged (fixed 4351, false 5; second look false 6/14 455).
- Contractions and `ill` also read the sentence being typed on its own (`sentence_p_fr`, from
  an even prior): after `Je suis fatigué ce soir.` the running P(fr) is still high, but `im`
  starts an English sentence and becomes `I'm`.
- A French past participle after its auxiliary (`participle.rs`): `il a mange` -> `mangé`,
  `je suis tombe` -> `tombé`, `il n'a pas mange`, `il a déjà mange`. The typed form is often a
  word of its own (il mange, une tombe), so only the word before decides: a form of avoir or
  être (a bare `a` only after a subject, else it may be `à`), up to two adverbs between. The
  `-é` form must be ≥ 0.02× the typed word after avoir (`j'ai envie` stays), ≥ 0.25× after
  être and above any other accented spelling (`il est calme`, `c'est vide`, `il est élève`
  stay). Needs P(fr) ≥ 0.6, or ≥ 0.3 when a French pronoun is the subject (`il a`, `tu as`:
  too short for the estimate), so `such as resume` stays. A word typed with an accent is left
  (`elle est prête`). Eval: fixed 4351 -> 4384, clean false 5 (unchanged).
- The same place fixes the infinitive typed for the participle and back (`participle::find`,
  `infinitive_slot`): `j'ai manger` -> `mangé`, `je suis aller` -> `allé`, `lui as-tu prêter`
  -> `prêté`, `vous avez mangez`; and `je veux passé` -> `passer`, `tu devais appelé`, `elle
  s'est fait piqué`, `pour/sans` + `-é`. A `-ez` form must be rarer than the form it becomes (`aller chez` stays). Left: `c'est aller` (ce + être), `j'ai été manger`
  (spoken: went to eat), an adjective (`il est fier`: `fié` ≤ 0.03× after être, 0.01× after
  avoir), `le`/`la`/`les` before the word (an article as often: `je veux le résumé`), `fait`
  after an article or `est` (`un fait isolé`, `c'est fait main`), `à`/`de` (nouns follow:
  `étude de marché`), `sembler` (`il semble fatigué`). The `-er` form needs ≥ 0.02× the typed
  `-é`. Second-look set, fr-participle: test 84 % -> 95 % (76/80), all 77 % -> 95 %, no new
  false change; word eval fixed 4387, clean false 5.
- A missing space with a one-letter half (`a`, `i`, `à`, `y`), both halves ≥ 25 per million,
  4+ letters: `alot` -> `a lot`. A reverted split stays reverted.
- Accent plus one dropped letter when P(fr) ≥ 0.35 and nothing is one edit away: `ecolle` ->
  `école`. Leaving out one letter of a double costs 0.75 of a delete.
- A capitalised word at a sentence start gets SymSpell candidates. Up to 64 candidates kept.
- `index_min_fpm` 0.05: words with no frequency in the lexicon or the corpus are no longer
  correction targets (symspell.idx 50 -> 35 MB). Data files read with checked arithmetic.

## 3. Candidates and the edit model

**Lexicon** (`lexicon.rs`): one `fst::Map` from the lowercase form to an id (622k forms, 1.4 MB),
side arrays per id: language bits, EN and FR log-frequency (`u16`, 1/2000 of a natural log), flags
(`proper`, `abbr`, `fr_lower`, `us/gb/ca`, `nosuggest`, `cased`), the form itself, and the
dictionary casing of words whose only spelling is capitalised. A form missing from the lexicon but
frequent in the n-gram corpus (≥ 3 per million, not an unaccented French word) is protected
(`corpus.idx`): names, slang, domain words the dictionaries lack.

**SymSpell** (`symspell.rs`): every form is filed under the hashes of its 7-letter prefix with up to
two letters deleted (distance 2 for forms ≥ 0.5 per million, else 1). Lookup hashes the typed
prefix's deletes, probes a flat open-addressing table (`data.rs`, 12-byte slots, mapped), and
verifies hits with the real OSA distance (bit-parallel, Hyyrö 2003: a column of the table per
machine word, read straight from the stored form; tested equal to the plain DP). 6.1 M entries, 50 MB.

**Accent skeleton** (`accent.rs`): French forms filed under their unaccented skeleton (`école` →
`ecole`; `œ` expands to `oe`). 197k entries, 3.3 MB. A non-word whose skeleton is a French word is
that word: when P(fr) ≥ 0.2 the accent candidates are the only ones, scored as French text; one
accent cost per differing letter, no position penalty. Several readings (`eleve`: élève / élevé) need
10:1 odds or nothing happens.

**Doubled letters and splits**: runs collapsed to two and to one; a lowercase unknown of ≥ 6 letters
split where both halves are words of ≥ 5 per million and the bigram is attested.

**Keyboard model** (`keyboard.rs`): US / US-International QWERTY and French AZERTY as key
positions. Substitution costs by relation: same key 0, adjacent 1.0, diagonal 1.4, same row 2.2,
far 3.0, Shift pair 0.8 (AZERTY `2` for `é`), accent difference 0.4. Transposition 1.0, deletion
1.2, insertion 2.2 (adjacent key 1.2, doubled letter 1.0). An edit on the first letter costs 1.5
more, on the last 0.3 more; a second edit costs 1.5 more (Damerau: 80 % of typos are one edit). The
weighted alignment runs on the stack and reports whether the first letter moved and whether a far
key was used. Each character is looked up once per word (case, accent, key, Shift pair, insertion
cost), not once per cell; the sums are done in the same order, so the costs are the plain
version's to the bit (tested). The language mix and the next word's score, the same for every
candidate of a word, are worked out once per word. Speed work is gated by `type-bench`
(crates/app/src/bin/type-bench.rs), which types the eval sets key by key and hashes every
correction and suggestion (docs/research/speed-plan.md). A learned `typed → intended` pair lowers the cost by 0.7 per accept (capped at 2).

**Language model** (`lm.rs`, `lid.rs`): per language, unigram counts per id and a flat table of
bigram counts (`<s>` and `<num>` are pseudo words). Stupid back-off with a 0.75 discount. The two
languages are mixed by the running P(fr), sharpened (`w_fr ∝ P(fr)²`) so that at P(fr) = 0.1 the
French model weighs 1/81. A word the lexicon gives no frequency falls back to its corpus count. The
char-trigram model (40 symbols, trained from the lexicon weighted by frequency) says whether an
unknown word looks English, French, or neither.

### 3.4 Cross-language accents

`ca`, `tres`, `meme`, `the`, `role` are English words, so "c'est ca" never reaches the unknown-word
path. The rule (`Engine::accent_cross`): the context is strongly French (P(fr) ≥ 0.8), the word is
lowercase (or capitalised at a sentence start), a French accent sibling exists with ≥ 10 per million,
the typed form is absent from French or at least 5× rarer there than the sibling, the sibling beats
the typed form by ≥ ln 50 in the French model alone (bigram included), and, for a word frequent in
English (≥ 100 per million, "the", "said"), the French bigram with the previous word is attested
("de thé" yes, "collègue saïd" no). `a/à`, `la/là`, `ou/où` never qualify (the typed form is a
frequent French word): they stay the opt-in real-word pairs of SPEC §5.

Added 2026-12-16:
- `ca` is no French word (its 398 per million are `CA`, the turnover of business news): always `ça`
  (`Engine::cedilla`), but in English text (P(fr) < 0.25, or the next word is far more English than
  French while P(fr) < 0.5), before a date (`ca 1900`, `ca. 1850`, `ca June`: circa), before a ZIP code
  and after a Californian place (`San Diego, ca`; not `San Francisco, ca te dit`). Corrected at its own
  space; the next word can put it back (`typing.rs::read_ahead`). After a pair the corpora know, a date
  behind a period opens a sentence (`c'est ça. 2024 ...`).
- Below P(fr) 0.8 the French reading of the word between its two
  neighbours must beat the English one by `accent_cross_reading` (ln odds, 4), with a French pair the
  corpora saw; asked at the word's space and again when the next word ends. Only for
  words French does not have, with one accented form (not `tu me tues`, `il depose`, `frederic`).
- The word after may start with an elision (`ca m'a`: the pair counted is `ça m'`).

`slip-bench accent` on the held-out sentences: `ca` put back 99.8% (6,487 of 6,503; was 12.9%), all
words whose bare form the lexicon knows 47.1% (was 39.2%; most of the rest is `a`, `ou`, `la`), none
of the earlier ones lost, no word changed in 2.2 million words of English. A `ca` planted in
English sentences is changed in 5% of them, mostly as the first word before a name.

Added 2026-12-13 (the web pass: real English text with injected slips, `sent-eval --suite web`):
- Chat words are left as typed in any casing (`chat.rs`): about 170 abbreviations and slang
  words (`idk`, `tbh`, `thx`, `lowkey`, `yeet`, `ngl`) and developer words typed in chat
  (`npm`, `repo`, `config`). A word stretched for emphasis is left too: a run of four letters
  (`soooo`), or three where the doubled form is no better than the single one (`sooo`, `gooo`,
  `yesss`, `hmmm`). Three of a letter is a slip when the doubled form is the word (`willl`,
  `alll`, `offf`, `goood`, `seeeing`).
- A trailing dash is wrapping punctuation (`reviews-`), and a bracket inside a word marks
  notation (`one(s)`): left.
- More contractions typed without the apostrophe: `theyd`, `youd`, `hed`, `thatll`, `mustve`,
  `shant`, `whatre`, `oclock`… And possessives whose word has no plain `-s` plural:
  `everyones`, `childrens`, `wifes`, `bosss` -> `'s` (`countrys` stays: it may be "countries").
- A short word's target needs no attested pair when the previous word is so rare the pair would
  not be expected in the corpus (fewer than 3 expected), the target is ≥ 300 per million and
  one cheap slip away: `Kueck qas` -> `was`, `warming oyu` -> `you`.
- A long word made of known parts is not respelled two slips away (`correct::made_of_parts`):
  an English prefix and a word (`unprofessionalism`, `onboarding`), a word and a suffix
  (`knowledgement`, `dancewear`), or two common words (`gamestop`, `understaffing`).
- A short word that is only a name or an acronym in the lexicon, typed in lower case one swap
  or one neighbouring key from a very common word that follows the previous word at least 0.3 %
  of the time, is that word: `staff adn great` -> `and` (not `ADN`); `my amd` stays `AMD`.
- Two candidates that are forms of one word (`correct::same_word`: tomato / tomatoes,
  successful / successfully, service / services) are no doubt: the one ending with the typed
  word's last letter is taken (`tomatos` -> `tomatoes`, `succesfull` -> `successful`). The
  second look does the same for its spelling candidates.
- **Read-ahead** (`Context::after`): a word left as typed is decided again once the next word
  is done, with that word as right context. Every candidate's language-model score gains
  `w_right · (ln P(next | cand) − ln P(next))` (`w_right` 1.5): how much the candidate predicts
  what was typed after it (`htis morning` -> this, `tke a look` -> take). A short word's target
  may also be attested by its pair with the next word. The app keeps the last word left as
  typed (`typing::Machine::held`) and, when the next word ends after one space with nothing
  changed in between, asks again; a change goes through `sentence_fix` like a fix of the second
  look (the text must still be what was read, the rest is retyped, Backspace undoes it), with
  the second look on or off. Web set, engine alone: 91.9 % -> 93.3 %, web-private 90.0 % ->
  91.4 %, about 70–80 words per 4,400 rows, +1–2 false changes. The gain is held back by the
  word-pair data (300k news sentences): most pairs of chat text are not in it.
- Word eval after the pass: fixed 4387 -> 4444 (Careful), 4489 -> 4554 (Balanced), clean
  false 5 (unchanged). Web set, engine alone (Balanced): 88.1 % -> 91.9 % of sentences exactly
  right; web-private 87.4 % -> 90.0 %.
- `cost_transpose` 1.0 -> 0.75: a swap is the commonest slip. An apostrophe left out costs
  0.3 (`cost_delete_apostrophe`) with no position penalty, and a typed final `s` beside a
  possessive candidate is the possessive (`familys` -> `family's`; `varietys`, where `variety`
  is far more common, now stays rather than lose its `s`).
- A final g dropped in speech is left (`somethin`, `goin`, `nothin`: the word plus `g` is a
  word), when P(fr) < 0.6. More chat words: `welp`, `vid`, `convo`, `sesh`, `bday`, `fave`, `sus`.
- **Bigger word-pair data** (2026-12-13): the unigram and bigram counts now come from three
  Leipzig 1M-sentence sets per language (English news 2024, web 2018, Wikipedia 2016; French
  news 2023, Canadian web 2020, Wikipedia 2021): 3M sentences and ~62M tokens each, ten times
  the 300k news samples. Sentences of the evaluation sets are left out of the counts
  (`build_ngrams.eval_sentences`: 16 English, 2 French matched). `lm_en.bin` 18 -> 58 MB,
  `lm_fr.bin` 12 -> 58 MB, the data folder about 85 -> 170 MB. Word eval fixed 4444 -> 4491
  (Careful), 4554 -> 4596 (Balanced), clean false 5 -> 4 / 5. Web set, engine alone: 93.4 % ->
  94.2 %, web-private 91.5 % -> 92.2 %; default suites 70.0 % -> 70.4 %, engine false 3
  (unchanged). `w_right` stays 1.5 (flat from 1.5 to 3).
- With Wikipedia in the counts, names are far more frequent, so two guards: a name is never
  reached two slips from a lowercase word (`lineatus` is not `Linnaeus`), and a capitalised word
  one far key from a name of the same length is another name (`Hiller` is not `Hitler`; the
  misspelled names `Janurary`, `Cincinatti` are still fixed). "One far key" is read from the
  letters too (`correct::one_far_letter`), since 2026-12-13: the alignment read `Hiller` as a
  dropped t and a doubled l, with no far key in it, so the guard never fired (names mangled on
  first sight 3 -> 2 Careful, 5 -> 4 Balanced; `Hitlre` is still fixed). And a known word with a regular
  ending the dictionary lacks is typed on purpose (`correct::inflected_from`: `conferenced`,
  `counterparties`; a bare extra `s` is still a slip).
- The read-ahead may also switch a word the engine corrected to another correction (`pools ofr
  kids`: `ofr` -> of, then for once `kids` is typed), never back to what was typed. Web-private
  +0.2 points (`eveyr` -> ever -> every, `heer` -> her -> here).

### 3.5 Real-word slips and dropped letters (`realword.rs`, 2026-12-13)

A slip that makes another real word (`ans` for and, `thee` for the, `form` for from) passes
the spelling check. Once the next word is typed (the read-ahead), `realword::check` weighs the
known word against its one-slip neighbours with both neighbours of context, a noisy channel:

  llr(c) = [ln P(c | prev) + ln P(next | c)] − [ln P(w | prev) + ln P(next | w)] − cost(slip)

- Neighbours: the confusion pairs (then/than, affect/effect, its/it's, your/you're, …), a swap,
  an adjacent or diagonal key, an extra letter (not a doubled one), a dropped letter.
- Costs (`rw_cost_*`, ln): swap 0, drop 0.3, key 0.5, extra 0.5, confusion pair 0.5; another
  first letter +3, a letter added in front +2 more (`sand` is not `and`); another form of the
  same word (`run` / `runs`, `rung` / `run`) is never reached (+100).
- Guards: English only (P(fr) < 0.3); 2 to 12 lowercase letters; a typed word whose pairs
  are both attested at least 5 times stays; the candidate is no name, ≥ 20 per million and
  twice as frequent as the typed word, and both its pairs are attested (≥ 3).
- It changes the word when llr ≥ 4 (`rw_margin`) and leads the second-best by 1 (`rw_lead`).
- A typed word of 5 letters or more costs 1 more (`rw_cost_long`): long words typed are rarely a
  slip into another word (`occasional rainy or` -> rain, `only groan in` -> grown and `He faxed it`
  -> faced scored 4.1–4.4, against 4.6 for `went ans got`). Held-out clean text: 6 fewer false
  changes; real-word fixes on both web sets unchanged. (`rw_need_prev`, no slip without a known
  word before, is off: it cost 1–2 fixes for 1 false change.)
- Web set, engine alone: real-word slips fixed 48 -> 97 of 481 (with the two rules below),
  false +2; web-private 46 -> 90 of 382, false +1. Lower thresholds add mostly false changes (llr 2: +18 false).
- A dropped final g is left only for a listed set of spoken forms (`chat::G_DROPPED`: talkin,
  goin, nothin, …), no longer for any word + g (`financin` is a typo).

**Bare contractions that are words or names** (`pronoun.rs`): `Ive` (I've, or Jony Ive), `Im`,
`Ill` / `ill`, `Id` / `id`, `hell`, `shell`, `wed`, `well`, `lets`. Decided once the next word is
typed, by grammar first, then the word pairs:
- A name or the word itself where I or he cannot stand: after a first name or title (`Jony Ive`,
  `Mr Ive`), a determiner (`the id`, `an im`, `a shell`), a preposition taking an object (`by Ive`,
  `to hell`; not `on`, `like`, `than`); the same word written as a name earlier in the text; `will`
  before an -ed or -ing word (`ill prepared`, `ill fitting`); `well` before a participle (`well put
  together`, `well done`); `Ive said,` between commas (a reporting clause) is left.
- Otherwise the contraction must fit both neighbours better than the bare word by the raw pair
  counts (the `pair_fit` of §3.5): by 1 for a capitalised I-form mid-sentence (the capital already
  says I), by 2 where a clause starts (comma, `and`, `think`, `of course`, `sure`), by 3.5 elsewhere.
  `that I've` 538 against `that ive` 0, `I'd love` 432 against `id love` 3; `ill health` (111),
  `feel ill` and `what the hell` keep the word.
- The generic real-word check leaves these words (`wed love` was becoming `we love`), and the old
  "ill after a comma" rule now waits for the next word and defers to this one (`bereavement, ill
  health`). Lowercase `im`, `ive` are still I'm / I've at once, unless the grammar says a noun or
  name (`an im`, `by ive`).
- Bench (`pronbench`, a temporary example, over the Leipzig sentences, which are in the counts):
  edited news, ~11,000 bare words: 1 real false change (`short-term lets`), a dozen fixes of
  slips in the news text itself (`im happy`, `ill fight for them`). Web text, apostrophe left out:
  im 99 %, ive 97 %, Ill 92 %, ill 89 %, Id 85 %, id 77 %, Ive 77 %, let's / we'll 72 %, he'll 65 %,
  we'd 58 %, she'll 56 % put back; wrong replacements 3 in ~46,000 (the rest left when unsure).

**Close ties, next word read** (`correct::pair_tie`): two one-slip candidates whose scores are
within the runner-up margin were left alone (Ambiguous). With the next word known, the raw pair
counts on both sides now decide, `ln c(prev, c) + ln c(c, next) − ln c(c)` (0.5 added to each
count), when one leads by 2 (`tie_pair_margin`), and only for the rarer of the two: the pairs
overturn the pull of frequency, never add to it. `obviously tke her` -> take (`take her` 255,
`the her` 13), `tae my upvote` -> take, `thne` -> then; `fom` is not pushed to `for`. Not on a
capitalised word or a name. Web +10 sentences (dropped letters 271 -> 277 of 340),
web-private +7 (251 -> 253 of 310), false +1 each. `the` / `this`
for `ths` stays a real tie (`after the weekend` is more common than `after this weekend`): that
one is the second look's.

**Marks and words the user already kept** (2026-12-13, from the held-out clean set below):
- A word that starts with a mark (`-you`, `,they`, `` `honesty ``), holds a comma, a long dash or
  `--` between two words (`ago,they`, `world—it`, `two--fold`), or ends in a hyphen that cuts it
  off (`thr-`, `uphi-`) is left as typed (`Gate::Symbol`). The engine used to drop the mark, or
  the second word (`world—it` -> world). The app splits at commas and dashes, so mostly the
  hyphen cases reach it there.
- An unknown word of 3+ letters that already stands in the text before the caret (typed and
  kept, any case) is left (`seen_in_text_gate`, `Gate::WindowWord`): a name, a brand, a trade
  word the user repeats.
- Held-out clean set, engine alone: false changes 215 -> 172 in 298,825 words (0.72 -> 0.58 per
  1,000); web 62 -> 60, web-private 62 -> 57; no fix lost on either web set or the word eval.

### 3.6 Two words together: a moved space, `a` / `à` (`pair.rs`, `decide_pair`, 2026-12-15)

The app asks `Engine::decide_pair(ctx, first)` after each letter of a word that follows another
by one space, before it asks `decide` for the word alone. A replacement covers both words.

**A space one letter off.** `un epomme` (early) and `unep omme` (late) hold every letter of
"une pomme". `shift_readings` moves the space one letter each way and keeps a reading when both
new words exist (an elision counts as two words; one word may get its accents back). It compares

  new = ln P(first' | before) + ln P(second' | first')

with two readings of what was typed:

- `old`: the pair as typed, unknown words read as `decide` would fix them, at what the typo costs;
- `respelled`: the best pair with the space where it is and a word respelled by one letter, each
  at its keyboard cost (`ofr it` is "for it" before it is "of rit"), or one letter typed for the
  two that meet at the space (`abou this` is "about this", not "about his").

`shift_odds` turns these, the counts and the shape of the pair (`pair::features`) into ln odds
with three small logistic models (`ps_weights`): no, one or two typed words unknown to the
dictionary. `ps_min` is what each needs. tools/eval/fit_pair.py fits them. Edges count too:
`didn' tknow`, `pasd 'effet`, `Iw as`. Names, acronyms, words of the user's, undone pairs and a
participle its auxiliary was waiting for (`tu as bu ta`) are left.

**`a` / `à`.** Asked after the space (`allé a uclub` is "au club"). In French text,
`pair::grave_features` reads the clause: the counts of `x a`, `x à`, `a y`, `à y`; whether the
clause has its verb already (a verb is a word often seen after je, tu, il, ...); what the word
after is (infinitive, participle, noun). One logistic model (`ag_weights`, fitted by
tools/eval/fit_grave.py on plain and on chat-style sentences) gives the odds of `à`; `à` for `a`
needs `ag_to_grave`, `a` for `à` needs `ag_to_verb`. The first rules (`ag_right`, `ag_left`, a
subject right before) still hold beside it. Never `à` where `la`, `au`, `sa` fits better
(`fermer a porte`), after `quel` / `combien`, or before what one has (`a tort`, `a ses raisons`).

Measured with `slip-bench` on Tatoeba sentences left out of the word-pair model (tuned on one
half, these are the other half; balanced strength; 2026-12-16):

| | French | English | 0.3.4 |
|---|---|---|---|
| moved spaces put back | 90.2% | 89.6% | 80.3%, 76.8% |
| ... read as something else | 0.012% | 0.004% | 0.047%, 0.004% |
| correct word pairs changed | 53 in 2,009,426 | 1 in 1,235,449 | 38, 1 |
| ordinary typos misread as a moved space or `a`/`à` | 0.031% | 0.009% | 0.044%, 0.005% |
| `a` / `à` swaps fixed | 71.3% | | 53% |

Most of the 53 are typos of the corpus itself (`Tom à dit`, `Il va a l'école`). Real typed English
(web treebanks, GitHub text): 7 in 449,825 pairs, most of them repairs. `type-bench` against
0.3.4: 14 lines of 10,136 changed, 13 of them for the better; the key path is about 25% faster
(the typo comparison is skipped for pairs that cannot win).

## 4. Protection and the decision

The weights of 02 §4.2 are parameters (`params.rs`, `w_*`), summed in log-odds from a bias and
squashed: capitalised mid-sentence, capitalised at a sentence start (and a long one, SPEC §14.4),
confident / hesitant typing, confident sightings this session (capped), a window-word neighbour
(`Thrallmars` with `Thrallmar` on screen), nearest word at distance 2, rare target, first letter
changed, far key, two candidates close together, long and pronounceable, looks like neither language
/ strongly like one, after a determiner, after a place preposition.

Then `τ = τ_base + k·protect`. At `protect ≥ 0.6` no distance-2 fix, at `≥ 0.85` none at all.
A distance-2 candidate also needs ≥ 5 letters, ≥ 5 per million, a lowercase word, and a 10:1 lead.
A word of ≤ 3 letters needs the bigram with the previous word attested for the candidate. A candidate
is judged against its peers at the same distance: a frequent word two edits away does not make a
single transposition doubtful (02 §1.5). Doubt (the runner-up within the margin) means leave it.

Known hard case (02 §4.2): a brand-new capitalised name one edit from a common word, at a sentence
start, in a fresh window (`Thorne` / `Throne`). The engine corrects it; Backspace restores it, the
session remembers, the second revert makes it permanent. The eval reports these "near-word" names
apart.

## 5. Parameters

All in `crates/engine/src/params.rs`, one `Params` struct with documented fields and the shipped
values as `Default`. `eval --param name=value` overrides one, `--params file.json` all,
`--tune [passes] --random [draws]` runs the tuner (§8). The values were set by random search plus
coordinate descent on the M1 test sets (docs/research/M1-engine.md §4); the knobs that matter most
are `tau_base`, `k_protect`, `w_bias`, `margin_runner_up`, `log_p_unknown`, `lambda_lm`,
`cost_first_letter`, `w_cap_mid`, `w_cap_start`, `w_cap_start_long`.

## 6. The personal model (`personal.rs`)

| | |
|---|---|
| User list (`dictionary.txt`) | `word` (never correct), `Word!` (always this casing), `typed => intended`, `#` comments. `load_user_list` / `user_list_text` keep comments and unknown lines |
| Learned store | One tab-separated record per line, tagged `W` word, `P` pair, `S` sightings, `A` app word, `G` group; `learned_text` / `load_learned` |
| Undo then edit | The app calls `on_reject` at the undo (the pair stops for the session, nothing counted, the typed word not protected) and `on_revert` only once the restored word is kept (the next word starts with it untouched). Edited instead: `on_self_correction(typed, what the user wrote)`, a decaying prior like accepts (app `typing.rs`, `PendingRevert`) |
| Reverts | `on_revert`: 1 → the pair is suppressed for the session and the typed word joins the session lexicon; `reverts_to_learn` (2) → permanent "keep as typed" (`Source::Reverted`). A casing-only revert stores the casing at once. Reverts never decay |
| Accepts | `on_correction` (the app calls it once the correction stood past the next boundary): decayed count, half-life 60 days, a prior for the edit model |
| Confident use (off) | **Off since 2026-12-06** (`learn_from_typing` = false, the user's decision: only an undone correction teaches a word; their own `tyo`, typed fast four times, had been learned). With it off, `on_word_typed` does nothing and `on_session_start` drops `Source::ConfidentUse` words, sightings and app words (`Personal::forget_typed`); the M1 scores did not move. With it on: `on_word_typed` for an unknown word typed with no Backspace and no pause > 1.5 s: 3 sightings across 2+ sessions, or 5 in one, promote it (`Source::ConfidentUse`); ≥ 80 % one casing with inner capitals or all caps → forced casing. One sighting already protects (+1.5 log-odds), two make the word untouchable for the session |
| Apps and topics | (off with confident use) 2 confident sightings in an app key put the word in that app's lexicon; `set_group("WoW / roleplay", ["Wow.exe", "Discord.exe"])` makes grouped apps protect each other |
| Never learned | Password-like tokens: 16+ characters mixing case, digits and symbols |

## 7. Data files (`build-data`)

`data/build/*.tsv` (docs/M1-DATA-CONTRACT.md) → `data/build/bin/`:

| File | What | Size |
|---|---|---|
| `lexicon.fst` | form → id | 1.4 MB |
| `lexicon.side` | language bits, frequencies, flags, forms, dictionary casings | 13.2 MB |
| `symspell.idx` | delete hashes → ids | 50.1 MB |
| `accent.idx` | skeleton hashes → ids | 3.3 MB |
| `lm_en.bin`, `lm_fr.bin` | unigram counts, bigram table | 15.1 + 8.8 MB |
| `lid.bin` | two char-trigram tables | 0.3 MB |
| `corpus.idx` | corpus-frequent words missing from the lexicon | 0.02 MB |

92 MB in all, built in ~2 s, mapped in 0.3 ms (page faults on first touch: the max latency). Every
file starts with an 8-byte magic and a version; a stale file is refused with its name. Options:
`--d2-min-fpm` (0.5), `--corpus-min-fpm` (3), `--index-min-fpm` (0).

## 8. Evaluation (`eval`)

Reads every `*.tsv` and `clean_*.txt` under `data/eval/` and `data/eval-private/` (or `--eval DIR`).
Rows run with confident typing stats, the `lang` tag as the P(fr) prior (0.7 / 0.3; the stand-in for
the app's per-app history), a space between the context and the word unless the context ends with an
elision apostrophe, the `window=` tag as the window set, and for `kind=name` a fresh personal model
and session per row (`first=yes`) or one prior confident sighting ("seen before"). Clean files feed
each word to `on_word_typed` and (unless `--no-window`) to the window set, as the app would. At a
field start a lowercase gold does not argue with the sentence capital (except in the capitals set).
`kind=realword` rows and near-word names are reported apart.

Outputs per file and overall: FCR per 1,000 clean words, name mangling first / seen, precision,
recall, recall on distance-1 words of 4+ letters, accent precision and recall, latency p50 / p99 /
max. `--json`, `--dump-errors N`, `--dump-misses N`, `--only NAME`, `--param`, `--params`,
`--tune [passes] --random [draws] --write-params f.json`. The tuner maximises recall(d1, 4+) + 0.2·recall
minus heavy penalties for every target of SPEC §5 missed (`eval::objective`); the personal model is
reset per file and per name row so no run learns the test set.

`sent-eval` (crates/sentence) types whole sentences through the engine and the second look. Since
2026-12-13 it also prints, beside "exactly right":
- every word that ended different from what was typed, split into made right, a mistake made into
  another wrong word, a right word made wrong (with how many distinct pairs, and per 1,000 clean
  words), and capital-only changes apart: the old "engine false changes" counted the sentence
  capitals and `i` -> I as false (492 of the web set's 554). Web, engine alone: 2,587 changes,
  95.3 % right, 59 wrong fixes, 62 false (36 distinct, 0.89 per 1,000).
- for each mistake not made right, whether the right word was among the candidates (the engine's
  or the second look's, `Reviewer::candidates_for`): web 56 % (a choice problem), the rest never
  proposed; the default suites 97 %.
- of the second look's false changes, how many repair a mistake of the source text: the
  reviewed list `data/eval/web_en_accepted.tsv` (`--accepted FILE` for another one). The count
  of false changes stays whole.
- `--log FILE` writes one line per look (candidates with kind, cost, score and own lead; the
  typed word's own score and token count, the candidates' token counts, the frequencies) and a
  `#checks` line when a decided change was read again (the first choice, the lead with a full
  stop at an open end, the lead at the second reading). `--ids FILE` runs only the rows listed:
  the rows with a change in an earlier log are enough to measure a rule that only refuses
  changes (a held-set check in a minute instead of forty).
- `--suite held`: 19,614 clean sentences (298,825 words) of UD English EWT and GUM, none in the
  word counts (Leipzig only) nor in the web sets (`tools/eval/build_held.py`, private: GUM is
  non-commercial). Big enough to measure 1 false change in 10,000 words.

## 9. Suggestions (`predict.rs`, `phrases.rs`)

`Engine::suggest(before, prefix, app, p_fr_prior, layout, n)`: up to `n` words for the caret.
- **Completion** (`prefix` of 2+ letters): a lazy index (built on the first call) holds the 96
  most frequent words per 2-letter prefix, plus an accent-folded copy (`ec` finds `école`); the
  fst range (at most 2 000 read) runs only when the index gives fewer than 16 hits. Skipped:
  `nosuggest`, abbreviations, proper names unless the prefix has a capital. Scored by the
  bigram mixture `lm_logp(word | previous word)`, normalised over all of them, the typed word
  itself included (so `in` does not become `information`). Kept: words that add 2+ letters.
  After an elision the stem completes (`l'ec` -> `l'école`); with nothing found from 4 letters
  on, one swapped pair of letters is tried (`shco` -> `school`). The user's own and learned
  words join with the share the dictionary leaves (0.35 x (1 - best)), in their own casing
  when the dictionary does not know them (`WinAutocorrect`).
- **Next word** (empty prefix): the corpus's 24 most frequent followers of the previous word
  in each language (`lm_*.bin` v2; a v1 file has none) plus the 64 most frequent words, scored
  by `exp(lm_logp)`. An elision (`d'`, `qu'`) is never a next word: it is glued to its word.
- **The user's phrases** (`Phrases`): the followers of "previous two words" blended with those
  of "previous word", in the app's table and in the global one, filtered by the prefix. Mixed
  as P = a·P_app + g·P_global + (1 − a − g)·P_lm with a = 0.75·n_app/(n_app + 2) and
  g = (1 − a)·0.7·n_global/(n_global + 2) (n = counts seen in that context). Phrases hold both
  languages: in clearly French text (P(fr) ≥ 0.8) a follower the dictionary knows only in
  English, or 20+ times more often in English (`i`), is not offered, and the other way round.
  A learned elision follower comes with its own most frequent follower (`l'` -> `l'école`).
- Shown when the best reaches `suggest_min_p` (0.30; `suggest_next_min_p` for a next word),
  alternatives from `suggest_alt_min_p` (0.06). Casing: the dictionary's (Paris), the prefix's
  (PROD -> PRODUCTION, Prod -> Production), a sentence capital for a next word.
- `eval --suggest` (clean_en, clean_fr, clean_mixed in that order, learning each line after it
  is read): how often a suggestion shows, top-1 and top-3 hits, keystrokes saved, latency.
  2026-12-06: 2 letters 23 % shown / 53 % top-1; 3 letters 44 % / 76 %, 13.6 % of keystrokes
  saved; next word 11 % / 39 % (French 35 %, was 9 % before the language filter). p50 20-40 µs,
  p99 under 0.4 ms.

`Engine::learn_phrases(text, sentence_start, app)`: runs of known words (lexicon, or the user's
own) in finished text; an unknown word, a number or punctuation ends a run, a sentence end
starts the next one with `^`. A French elision is two words, as the lookup reads them:
`c'est` is `c'` then `est`. Each run counts (a b) -> c and b -> c in the global table and in
the app's. Caps: 8 followers per context, 30 000 contexts globally, 8 000 per app, 40 apps (the
least used go first). A full follower list takes a new word by wearing its weakest down by half
each time; at one use or less the newcomer takes its place, so lists never freeze. Correction
never reads these tables.
