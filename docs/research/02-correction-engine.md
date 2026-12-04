# 02 — The correction engine (local, deterministic, sub-millisecond)

Research note, 2026-12-03. Part of the WinAutocorrect project (always-on Rust tray app, Windows 10 Home 22H2, EN/FR mixed typing).

Scope: the local engine that runs at each word boundary and decides whether to change the word just typed, and to what. It does not cover keyboard hooking, text injection, UI Automation plumbing, ghost text, or translation. Those are other notes. Where this note needs them (for example "visible window text"), it says what it needs and assumes another part delivers it.

Everything marked **[estimate]** is my sizing or timing guess, not a measured number. Everything marked **[unverified]** is a claim I could not confirm from a primary source today.

---

## 0. The short version

Build a **noisy-channel corrector with a very strict "leave it alone" gate**:

1. **Tokenise** the word just finished. Run cheap hard-gate checks (digits, internal capitals, URL, path, in personal lexicon, in window text, ...). If any gate fires: do nothing. ~5 µs.
2. **Look the word up** in a combined EN+FR lexicon (an `fst` set plus a frequency map). Known word → nothing to do (no real-word correction in v1, except a small, opt-in French accent list). ~1 µs.
3. **Generate candidates** with a SymSpell delete index (edit distance ≤ 2 for words ≥ 5 letters, ≤ 1 for shorter words), plus explicit transposition / doubled-letter / split-word / accent-strip variants. ~50–300 µs **[estimate]**.
4. **Score** each candidate: `log P(typed | candidate)` from a keyboard-aware edit model (QWERTY or AZERTY, chosen from the active layout) plus the user's personal error pairs, plus `log P(candidate | previous 1–2 words)` from a small quantised bigram/trigram LM mixed across EN and FR by a per-window language estimate. ~20–100 µs **[estimate]**.
5. **Decide**: correct only if the best candidate beats the typed form by a margin that grows with the word's "protection score" (how much it looks like a deliberate name or new word). Otherwise leave it.
6. **Remember** what happened. Learn from backspaces, reverts, and repeated confident use. Undo on immediate Backspace.

Target: under 0.5 ms per word boundary on the 9800X3D, under 300 MB RAM **[estimate]**, zero network. The whole thing fits in a few hand-written Rust modules plus two or three small, permissively licensed crates (`fst`, optionally `triple_accel`).

The two things that make this better than the iPhone keyboard are **(a)** the protection score (section 4) and **(b)** the personal error model with proper revert learning (section 3). Those are where to spend the effort. The candidate generator and the LM are solved problems.

---

## 1. Candidate generation

### 1.1 What errors actually look like

Damerau's 1964 study found that about 80 % of misspellings were a single error of one of four types: insertion, deletion, substitution, or transposition of adjacent letters. Kukich's 1992 survey reports a corpus where 78 % of non-word errors were single-error misspellings, confirming Damerau ([Damerau–Levenshtein distance, Wikipedia](https://en.wikipedia.org/wiki/Damerau%E2%80%93Levenshtein_distance); [Brill & Moore 2000, ACL](https://aclanthology.org/P00-1037/)). Practical consequence: edit distance 1 (with transpositions) covers most real typos. Distance 2 adds a long tail but also most of the false-positive risk. Distance 3 is not worth it for live correction.

For a typist (as opposed to a speller) the common patterns are:

- adjacent-key substitution ("hwllo" for "hello"),
- transposition ("teh", "hte"),
- doubled letter ("hellllo", "comittee"),
- missing letter ("recieve" is a spelling error; "helo" is a typing error),
- space errors: missing space ("thequick"), extra space ("th e"), space hit early so the next word starts with the tail ("th equick").
- on AZERTY: digits typed instead of accented letters when Shift is stuck or forgotten, and "a" for "à" because à is on the 0 key.

### 1.2 Approaches, speed, memory

**SymSpell (symmetric delete).** Precompute all strings reachable from each dictionary word by deleting up to *k* characters; store them in a hash map pointing back to the words. At lookup time, generate the deletes of the typed word (only deletes: cheap), look each up, then verify the true Damerau–Levenshtein distance for the hits. Lookup cost is independent of dictionary size and is in the microsecond range. The original author's Rust port, `symspell_rs`, is MIT licensed, as is the older `symspell` crate (reneklacan) and `symspellrs` (MIT/Apache-2.0) ([symspell_rs README](https://docs.rs/crate/symspell_rs/6.7.5/source/README.md); [symspell 0.5.2](https://docs.rs/crate/symspell/latest); [symspellrs](https://docs.rs/crate/symspellrs/latest)). Memory is the cost: the delete index for a 100k-word dictionary at distance 2 is millions of keys. SymSpell's "prefix length" trick (index deletes only on the first 7 characters) keeps this bounded. **[estimate]** 60–150 MB for ~300k EN+FR forms at distance 2 with prefix length 7; a few MB at distance 1. Measure before committing. SymSpell also has a compound/segmentation mode that handles "thequick" and "th e", but its quality on short fragments is mediocre; treat split-word handling separately (1.4).

Verdict: use SymSpell. The algorithm is ~200 lines; given the user's preference for few crates, hand-roll it. The crates are fine references and all MIT.

**BK-trees.** A metric tree over the dictionary using edit distance. Simple, small memory (one node per word), but a distance-2 query touches a large fraction of the tree (thousands of distance computations) and is 10–100× slower than SymSpell. `bk-tree` 0.5.0 (MIT, uses `triple_accel`) and `b-k-tree` (MIT) exist ([bk-tree](https://docs.rs/crate/bk-tree/latest); [b-k-tree](https://lib.rs/crates/b-k-tree)). Verdict: not needed.

**FST + Levenshtein automaton.** The `fst` crate (BurntSushi, MIT/Unlicense) stores a sorted set of strings as a finite-state machine, memory-mappable, roughly 10 bytes per key on Wikipedia titles (inferred from 16 M titles → 157 MB in the author's post; a dictionary of words with shared prefixes/suffixes compresses better) ([fst docs](https://docs.rs/crate/fst/latest); [Index 1,600,000,000 Keys with Automata and Rust](https://blog.burntsushi.net/transducers)). With the `levenshtein` feature, you intersect the set with a Levenshtein automaton to enumerate all words within distance *k*. The search itself is fast; **building** the automaton per query can be costly and is the limiting factor: the docs warn construction "may not be" fast and can fail if it grows too large ([fst Levenshtein module](https://docs.rs/crate/fst/0.4.4/source/src/automaton/levenshtein.rs)). The `levenshtein_automata` crate (from tantivy, MIT) precomputes a parametric DFA so per-query construction is cheap; I have not benchmarked it here **[unverified]**. The `fuzzies` crate wraps `fst` + Levenshtein automata into a spellchecker; its benchmarks are self-reported ([fuzzies](https://docs.rs/crate/fuzzies/0.4.2)).

Verdict: use `fst` as the **exact-lookup lexicon** (is this a word? what is its ID?) because it is compact, memory-mapped, and gives a stable integer per word. Use Levenshtein automata only as a **fallback** for the rarer, long words not in the SymSpell index. Do not put it on the hot path unless benchmarks show the parametric DFA version is under 100 µs.

**Edit-distance verification.** `strsim` (MIT) has Levenshtein, OSA, Damerau–Levenshtein ([strsim](https://docs.rs/crate/strsim/latest)). `triple_accel` (MIT) is SIMD-accelerated but byte-only, no Unicode ([triple_accel](https://docs.rs/triple_accel)). Words are short (≤ 20 chars); a hand-written OSA on `[char; 32]` stack arrays is a few hundred nanoseconds and avoids allocation. Hand-roll it.

**Hunspell-compatible checking.** `spellbook` (helix-editor, MPL-2.0, "alpha", Rust rewrite of Nuspell, builds on x86_64-pc-windows-msvc) reads Hunspell .dic/.aff and passes most of the Hunspell test corpus ([spellbook](https://docs.rs/crate/spellbook/latest)). `hunspell-rs` (Apache-2.0) wraps the C++ library ([hunspell-rs](https://docs.rs/crate/hunspell-rs/0.3.2/source/README.md)). Verdict: use Hunspell dictionaries **offline** to expand affix rules into a flat word list once at build time (spellbook or the `unmunch` tool), then ship the flat list in an `fst`. Do not run Hunspell logic live: affix stripping is slower, and suggestion quality is not what we want anyway.

**Windows ISpellChecker.** Windows 8+ ships a COM spell-check API with Microsoft dictionaries for en-US and fr-FR; the `spellkit` crate uses it ([spellkit](https://docs.rs/crate/spellkit/0.4.0)). Useful as a free second opinion during development ("does Windows think this is a word?") and possibly as a lazy fallback for rare words. Latency of a COM call is unknown to me and probably not sub-millisecond on first use **[unverified]**. Not for the hot path.

### 1.3 Keyboard-adjacency edits

Substitution probability should depend on physical key distance. Shah & de Melo (LREC 2020) estimate per-character substitution probabilities with a QWERTY-adjacency prior and show this produces realistic typos ([Correcting the Autocorrect](https://arxiv.org/abs/2005.01158)).

Design:

- Two adjacency tables: QWERTY (US) and AZERTY (FR). Each is a map from key → list of neighbouring keys with distance 1 (touching) and 1.5 (diagonal). Also the Shift-pair for each key (AZERTY: `é`/`2`, `è`/`7`, `ç`/`9`, `à`/`0`, `ù`, and `m` next to `l`, `a` where `q` is, `w` where `z` is).
- **Ask the user which layout they use** at first run, but also read the active layout per foreground window with `GetKeyboardLayout(threadId)` (the hook module can supply the HKL on every focus change). Windows users often have both installed. Default to the detected layout; let the setting override.
- The edit model `P(typed | intended)` gives substitution cost: 0 for identity, low for adjacent keys, medium for same-finger/same-row, high otherwise. Give insertions of a neighbouring key (a "fat finger" insertion) a low cost too. Give the Shift-pair a low cost on AZERTY (typing `2` for `é`).

In candidate generation this is used as a **filter and ranking**, not to enumerate: SymSpell enumerates all distance-≤2 words; the keyboard model then scores. This keeps generation layout-independent and scoring layout-aware.

### 1.4 Specific generators to add on top of SymSpell

- **Transpositions:** SymSpell's delete trick finds transpositions as distance 2 (delete one char from each side). Verify with OSA distance so a transposition counts as 1 edit, and score it as a single, common error.
- **Doubled letters:** collapse runs of 3+ identical letters to 2 and to 1, and collapse any double to single, before lookup. Cheap, high-precision.
- **Missing space ("thequick"):** only when the token is unknown and ≥ 6 chars. Try every split point where both halves are known words with unigram frequency above a floor and the bigram is attested. Score the split as one edit with its own cost. Prefer this over any distance-2 single-word candidate when it exists.
- **Extra space ("th e"):** at a boundary, if the *previous* token is unknown and short (≤ 3 chars) and `prev + current` is a known word, offer the join. This requires looking back one token; the buffer already has it.
- **Early space ("th equick"):** join the previous unknown short token with the current token's first letter(s). Rare; only do it when `prev + cur[0]` is known AND `cur[1..]` is known. Leave for v2.
- **Accent stripping (FR):** map the typed word to its unaccented skeleton and look up all dictionary words with the same skeleton. "ecole" → "école", "deja" → "déjà", "etre" → "être". This is a separate, high-precision generator (section 5.3) and should run before SymSpell because it is cheaper and more certain.
- **Case-only candidates:** "iphone" → "iPhone" from the user dictionary (section 6).

### 1.5 Pruning before scoring

Keep at most ~20 candidates per word, in this order: user-dictionary hits, accent-skeleton hits, distance-1 hits sorted by frequency, split hits, distance-2 hits sorted by frequency. Drop distance-2 candidates entirely for words shorter than 5 letters (a 4-letter word at distance 2 matches far too much) and when the typed word is ≥ 8 letters and has a distance-1 hit.

---

## 2. Scoring

### 2.1 The noisy-channel model

Pick `c* = argmax_c  P(typed | c) · P(c | context)`. In log space:

```
score(c) = log P_err(typed | c) + λ · log P_lm(c | w_{-2}, w_{-1})
score(typed-as-is) = log P_err(typed | typed) + λ · log P_lm(typed | ...)   (if typed is a word)
                   = log P_unknown-word-prior(typed)                          (if it is not)
```

Correct iff `score(c*) − score(typed) > τ(protection, length, layout)`. The threshold `τ` is the key tuning knob, and it is **raised** by the protection signals in section 4.

**Error model.** Brill & Moore's generic string-to-string edit model (learned substitution of substrings, position-aware) cut error rate by about half versus simple single-edit models ([Brill & Moore 2000](https://aclanthology.org/P00-1037/)). We can get most of the benefit cheaply:

- Base cost per edit type: transposition and adjacent-key substitution cheapest, deletion and doubled letter next, far-key substitution most expensive.
- Position penalty: an edit at the first letter costs more (people rarely mistype the first letter; and a wrong first letter is also how names differ from words).
- Phonetic/orthographic substrings for spelling (not typing) errors: a small hand list for EN ("ie/ei", "ant/ent", "able/ible", "c/s", "ph/f") and FR ("é/er/ez/ait", "s/ss", "an/en", "ou/oo", "qu/c").
- **Personal pairs** (section 3): a learned table of (typed → intended) counts for this user that override the generic model.

**Language model.** A trigram with Kneser–Ney, pruned, quantised. KenLM's trie structure quantises probabilities and back-offs to any width from 1 to 25 bits; unigrams stay unquantised ([KenLM data structures](https://kheafield.com/code/kenlm/structures/)). `kenlm-rs` wraps KenLM for inference, but it is a C++ build and the user prefers lean dependencies ([kenlm-rs](https://docs.rs/crate/kenlm-rs/latest)). Recommendation: **build the LM offline with KenLM's `lmplz` (or a 200-line Python counter), then export your own binary format** and read it in Rust:

- Vocabulary = the lexicon IDs from the `fst` (so a word ID is shared by lexicon and LM).
- Unigram table: `u16` log-prob per word (quantised), ~300k entries → 0.6 MB.
- Bigram table: open-addressing hash of `(w1, w2) → u8 logprob, u8 backoff`, 5–20 M entries → 30–120 MB **[estimate]**. Start with bigrams only; add trigrams only if the eval set shows a clear gain. For correction (not prediction) bigrams carry most of the value.
- Lookup is one or two hash probes: well under 1 µs.

The LM is **also** the ghost-text engine's base layer, so build it once for both.

### 2.2 Real-word errors: worth it?

"form/from", "their/there", "ou/où", "a/à", "ces/ses". These are the classic confusion sets. The literature is clear that **detection** is the hard part: with a trigram model, correction once you know a word is wrong is easy, but deciding that a valid word is wrong, in a sentence where every word is a candidate, is where the errors come from ([Wilcox-O'Hearn 2014](https://arxiv.org/abs/1408.3153); [Jurafsky SLP3, ch. on spelling](https://web.stanford.edu/~jurafsky/slp3/slides/6_Spell.pdf)). Google's web-scale system (Whitelaw et al. 2009) reached a 3.8 % total error rate in English using enormous web n-gram counts and still treated autocorrection separately from flagging ([Whitelaw et al. 2009, EMNLP](https://aclanthology.org/D09-1093/)).

For an **invisible, always-on** corrector, every real-word false positive is a silent meaning change. That is the one thing the brief says must never happen. So:

- **v1: no real-word correction at all** for English. Known word → untouched.
- **v1 French: an opt-in, small accent-confusion list** (section 5.3) with a very high threshold (LM odds ≥ 100:1 and a left-context rule that agrees). Default off for `a/à`; default on for the non-word accent fixes (`ecole`, `deja`, `etre`, `ca`), which are not real-word errors.
- **v2, if the eval set shows it is safe**: a tiny English confusion set (≤ 30 pairs) with the same ≥ 100:1 rule, each pair individually switchable, each pair learning from reverts.

### 2.3 Thresholds and when NOT to correct

Baseline threshold, in natural-log odds: correct an **unknown** word only if the best candidate's score beats a floor and beats the second-best candidate by a margin. Concretely **[starting values, tune on the eval set]**:

- Distance-1 candidate, word ≥ 4 letters, candidate frequency ≥ 1 per million, no protection flags: correct.
- Distance-1, word ≤ 3 letters: correct only if the bigram with the previous word is attested for the candidate and not for the typed word. ("teh" → "the" passes; "tge" → ? fails because "the" is not the only option.)
- Distance-2: correct only if word ≥ 6 letters, candidate frequency ≥ 5 per million, the candidate is at least 10× more likely than the runner-up, and protection score < 0.2.
- Two or more candidates within a factor of 3 of each other: **do nothing**. Ambiguity means doubt; doubt means leave it.
- Any protection hard gate (section 4.1): do nothing.
- The typed word has been typed confidently ≥ 2 times before in this session: do nothing (section 3).
- The user is in a text field that looks like a password, URL bar, terminal, or code editor (another note decides this; the engine takes a flag): do nothing.

---

## 3. The personal error model

This is the differentiator. The iPhone learns, but opaquely and slowly, and you cannot see or edit what it learned (you can only reset the whole dictionary) ([iMore: reset keyboard dictionary](https://imore.com/how-to-reset-iphone-keyboard-dictionary); [Six Colors wish list](https://sixcolors.com/post/2019/11/wish-list-edit-ioss-autocorrect-dictionary/)). Reports say one accept/reject is enough to influence it and that the same typo made three times gets learned ([Macworld](https://www.macworld.com/article/220598/how-to-make-ios-autocorrect-work-for-you.html); [MakeUseOf](https://www.makeuseof.com/tag/fix-bad-autocorrect-entries-train-iphone-spell-properly/)). We should do the same things, but visibly, with counts the user can inspect.

### 3.1 Signals from the keystroke stream

The hook sees every key. Three events matter:

1. **Self-correction:** the user types `w1`, then backspaces into it (or over all of it) and types `w2`, then a boundary. If `edit_distance(w1, w2) ≤ 2` and `w2` is a known word: record `pair(w1 → w2) += 1`. This is the user telling us their own typo pattern. Do not record if `w1` was a prefix of `w2` (that is just continued typing) or if the user backspaced more than one word.
2. **Accepted correction:** we changed `w1` to `w2`, and the user kept typing past the next word boundary without touching it. Record `accept(w1 → w2) += 1`.
3. **Reverted correction:** we changed `w1` to `w2`, and within the next ~10 seconds, or before the next sentence end, the user deleted `w2` and typed `w1` again (exact or case-insensitive), **or** pressed Backspace immediately (3.4). Record `revert(w1 → w2) += 1`.

Store events in an append-only log (one line per event, JSON or a compact binary record) and in-memory aggregate tables. The log is also the input to the offline LLM review (section 9).

### 3.2 Counts with decay

Keep for each pair `(typed → intended)` a float count with exponential decay: `count ← count · 0.5^(Δt / half_life) + 1`. Half-life **60 days** for accepts and self-corrections; **no decay** for reverts and for anything the user set explicitly. Reason: a habit can fade; a "stop doing that" must not.

### 3.3 Reverts → suppression, exactly as the brief asks

- **1 revert** of `(w1 → w2)`: suppress that pair for the rest of the session, and add `w1` to a **session lexicon** so it is treated as a known word until the app restarts. Show nothing (a toast on every revert would be annoying). Log it.
- **2 reverts** (ever, any session, since reverts do not decay): make `w1` a **permanent personal word** with the casing the user typed, blacklist the pair permanently, and show one tray toast: *"Learned 'MKO'. Won't correct it again. Click to undo."* The user can also see it in the dictionary window.
- A revert of a **capitalisation** change (we changed `mko` to `Mko`, user typed `MKO`) counts as a casing preference, not a word revert: store `casing(mko) = MKO` immediately (one occurrence is enough, because retyping all caps is unambiguous intent).

Why 2 and not 1 for permanence: a single revert can be a mis-key or a one-off (a quoted misspelling). Two independent reverts of the same correction are almost never accidental. The brief's suggestion (1 = session, 2 = permanent) is right.

### 3.4 Backspace right after a correction restores the original

SwiftKey on Android has exactly this: "Undo autocorrect on backspace" reverts the corrected word to what you originally typed when you press Backspace ([Microsoft Support](https://support.microsoft.com/en-us/topic/how-to-use-undo-autocorrect-on-backspace-8fe9c0f2-03f4-44fd-8b57-385bf0580593)). I found no evidence that Apple's own iOS keyboard does this; the common iOS recipe is tapping the x on the bubble before accepting, or retyping ([Macworld](https://www.macworld.com/article/220598/how-to-make-ios-autocorrect-work-for-you.html)). So this is a place to beat the iPhone.

Design: after the engine injects a correction (`w1` → `w2` + the boundary character), the hook enters a 1-step "armed" state. If the very next key is **Backspace**, consume it, delete `w2` + boundary, retype `w1` + boundary, and record a revert. Any other key disarms. The state must also disarm on focus change and after ~5 seconds. This is 1 revert, so it also suppresses the pair for the session (3.3). Make this configurable; some users want Backspace to just delete the space.

### 3.5 Explicit user dictionary ("always write X as Y")

A plain text file the user can edit, plus a small window in the tray UI. Three kinds of entries:

- `word` — a known word. Never correct it. Casing is free.
- `Word!` — a known word with **forced casing**: `iOS!`, `McDonald!`, `Mosaic!`, `BridgeControl!`, `WoW!`. If the user types it in any other casing (as a whole word), fix the casing. This is a case-only correction and should fire even when autocorrect of spelling is otherwise suppressed for the word. The user can exempt sentence-start by adding a second entry (`mosaic` as a common noun) — rare.
- `typed => intended` — a replacement rule. `teh => the`, `pcq => parce que`, `addr => address`. These fire before any model and are exempt from thresholds. Same idea as iOS Text Replacement, but they also feed the error model as very strong priors.

Format suggestion: one entry per line, `#` comments, UTF-8, re-read on change (file watcher), kept in `%APPDATA%\WinAutocorrect\dictionary.txt`. Learned entries (3.3, 3.6) go to a separate `learned.txt` so the user's hand edits are never overwritten.

### 3.6 Learning new words from confident use

A token is **confidently typed** when: no Backspace inside it, no pause > 1.5 s inside it, and it is followed by a normal boundary. Count confident occurrences of each unknown token (decayed, half-life 60 days) with its casing. Promote to the personal lexicon when: `confident_count ≥ 3` across `≥ 2` separate sessions, **or** `≥ 5` in one session. Record the casing distribution. If ≥ 80 % of occurrences share one casing and that casing has internal capitals or is all-caps, also set a forced casing. (A user who always types `BridgeControl` wants it capitalised that way; a user who types `mosaic` and `Mosaic` does not get a forced casing.)

Until promotion, an unknown token that has been confidently typed once in this session already gets a protection bonus (section 4.2), so the second use in the same session is safe even before promotion.

### 3.7 What the user sees

A "Learned words" list in the tray UI with: word, casing, how it was learned (reverts / confident use / imported / hand-added), count, last seen, and a delete button. This is the thing iOS does not offer and people complain about.

---

## 4. Context-aware protection of unknown proper nouns and invented words

The requirement: never "fix" a fictional name the app has never seen, while still fixing real typos of common words. The two are distinguishable most of the time because **a typo is one edit away from a frequent word and nothing else; a name is usually not one edit from a frequent word, and when it is, there are other signals.**

### 4.1 Hard gates (never correct)

Any of these → stop before candidate generation:

- Token contains a digit, `_`, `@`, `#`, `/`, `\`, `:`, `.` inside (not at the end), or `+`. Covers URLs, emails, paths, handles, tags, version strings, code.
- Token has internal capitals (`BridgeControl`, `iOS`, `McDonald`, `WoW`) or is ALL-CAPS with ≥ 2 letters (`MKO`, `NASA`). Exception: a word of ≥ 5 letters in ALL-CAPS that is a known dictionary word is "shouting", not an acronym; still leave it alone (casing is the user's).
- Token is in the personal lexicon, session lexicon, imported lexicons, or the current window's text set (4.3).
- Token is inside backticks, a code block (the previous line starts with 4 spaces or a tab, or we are in an editor/terminal class window), or quotes with no spaces after the opening quote (likely a literal).
- The previous token is a title or honorific (`Mr`, `Mrs`, `Dr`, `M.`, `Mme`, `Lord`, `Lady`, `Saint`, `St.`) or a WoW-ish noun class the user configures (`Guild`, `Clan`).
- Length ≤ 2 (two-letter unknowns are initials or noise; the risk/benefit is bad).

### 4.2 Soft signals and the protection score

Compute `protect ∈ [0, 1]` as a logistic of a weighted sum. Start with hand-set weights (below), later fit them to the event log (section 8). Each signal is cheap to compute from data already in memory.

| Signal | Why it suggests "name/invented" | Weight (log-odds, start) |
|---|---|---|
| Capitalised mid-sentence (previous token is not sentence-end) | Proper noun | +2.0 |
| Capitalised at sentence start | Weak (every sentence starts capitalised) | +0.3 |
| Typed confidently (no backspace, no long pause) | Deliberate | +0.8 |
| Typed hesitantly (backspaces inside it) | Typo more likely | −0.8 |
| Seen before in this session as an unknown token (any casing) | Consistent use | +1.5 per prior sighting, cap +3 |
| Seen in the active window's visible text (UIA cache) | Already exists in the document / chat | +3.0 (near-gate) |
| Seen in the window class / app lexicon (per-app lexicon, 4.4) | Topic vocabulary | +2.0 |
| Nearest dictionary word is at distance 2, not 1 | Not a simple typo | +1.0 |
| Best candidate's frequency < 5 per million | Correcting *to* a rare word is rarely right | +1.0 |
| Candidate requires changing the first letter | Names differ from words at the start; typos rarely do | +1.0 |
| Candidate requires a far-key substitution (not adjacent, not same hand) | Unlikely typing error | +0.8 |
| Two candidates within 3× of each other | Ambiguity | +1.5 |
| Word is ≥ 8 letters and pronounceable (vowel/consonant pattern plausible, no 4-consonant cluster) | Invented word shape | +0.5 |
| Token is followed by `'s`, `s`, or a FR possessive pattern consistent with a name | Grammatical name usage | +0.3 |
| Char-trigram LM says "looks like neither EN nor FR" (section 5.1) | Invented / foreign | +0.8 |
| Char-trigram LM says "looks strongly like EN/FR but is unknown" | Typo more likely | −0.5 |
| Previous token is a determiner / preposition that usually precedes a common noun (`the`, `a`, `le`, `une`, `de`) | Common noun context | −0.5 |
| Previous token is `in`, `at`, `from`, `à`, `chez`, `vers` + capitalised token | Place name | +0.8 |

Then the decision threshold becomes `τ = τ_base + k · protect`, with `k` large enough that `protect ≥ 0.6` makes any distance-2 correction impossible and `protect ≥ 0.85` makes any correction impossible. In words: **the model may only win against a strong protection score if the typo is blatant** (distance 1, adjacent keys, very frequent target, no competing candidate, lowercase, hesitant typing).

Example: user types "Thrallmar" (a WoW place). Capitalised mid-sentence (+2.0), confidently typed (+0.8), nearest word maybe "Thrall" at distance 3 — no candidates at all → nothing happens anyway. User types "Kael'thas": apostrophe inside → hard gate. User types "Mosaic" lowercase as "mosaic": known word, untouched. User types "mosiac": distance-1 transposition of "mosaic" (frequent enough), lowercase, no protection → corrected to "mosaic"; the forced-casing rule then makes it "Mosaic" if the user set `Mosaic!`. User invents "Veyrith": distance-2 from nothing frequent → no candidate. User invents "Thorne" and types it at sentence start: "Thorne" is one edit from "throne" (transposition) — this is the hard case. Signals: capitalised (+0.3 only, sentence start), confident (+0.8), candidate changes letter order not first letter (0), "throne" frequency moderate. Protect ≈ 0.4. Distance-1 transposition to a frequent word with no competitor → the model wants to correct. **This will be wrong on the first use.** Mitigation: (a) the Backspace-undo restores it in one key; (b) the revert suppresses it for the session; (c) a second revert makes it permanent; (d) once typed once more it becomes a session-seen token (+1.5); (e) the WoW/roleplay per-app lexicon (4.4) learns it. Honest statement: a brand-new invented word that is exactly one transposition from a common word, typed once at sentence start in a fresh window, cannot be told apart from a typo by any local system. The design minimises the cost of that one mistake rather than pretending it cannot happen.

### 4.3 The window-text signal (UI Automation)

The strongest cheap signal is "this token already appears on screen". The UIA note should deliver, per foreground window, a **set of lowercased tokens** from `TextPattern` (document text) or, failing that, from the `Name` properties of visible elements, refreshed on focus change and every few seconds **on a background thread**. The engine only reads a `HashSet<u64>` of token hashes (or a small Bloom filter) for the current window; never block on UIA from the keystroke path. Also include the **user's own recent output** in that window (the last ~500 tokens they typed there) so a name typed in a chat that has scrolled away is still protected. Treat the cache as advisory: missing cache → no signal, not a block.

### 4.4 Per-app and per-topic lexicons

Key each lexicon by **process name + window class** (e.g. `Wow.exe`, `Discord.exe`, `WINWORD.EXE / story.docx` title prefix). When a token is learned (confident use, 3.6) record in which lexicon keys it was seen. Tokens with ≥ 2 confident sightings in a key join that key's lexicon even if they have not reached the global promotion threshold. Allow the user to **group** keys into a topic ("WoW / roleplay" = Wow.exe + Discord.exe + a Word document) in the UI; all lexicons in a group protect each other. Also allow a lexicon to be global (names used everywhere).

### 4.5 Importing names from files

Offer "Import names from file…" for:

- **WoW SavedVariables** (`.lua`): tokenise string literals and table keys; keep tokens with a capital letter or an apostrophe, length ≥ 3, not in the dictionary. The user's AddOns and WTF folders are known paths (see global CLAUDE.md), so the picker can start there. Only read; never write.
- **Story / lore documents** (`.txt`, `.md`, `.docx` via unzip of `word/document.xml`): extract capitalised tokens that are not sentence-initial, or that appear ≥ 2 times with the same capitalisation.
- Any text file: all unknown tokens that appear ≥ 2 times.

Show the extracted list before saving. Imported tokens go into a named lexicon (the file name) so they can be removed as a group.

### 4.6 Making wrong name corrections nearly impossible

Summary of the layered defence, in order of how much it buys:

1. Hard gates on shape (digits, caps, symbols) — eliminates most code, handles, acronyms, CamelCase.
2. Known-on-screen set — eliminates almost all repeated names in a document or chat.
3. Session-seen counting — a name used twice in a session is safe from the second use.
4. No distance-2 corrections for capitalised or confident tokens; no corrections at all when `protect ≥ 0.85`.
5. Backspace-undo and revert learning — bounds the cost of the remaining mistakes to one keypress and makes them not recur.
6. Per-app lexicons and imports — pre-load the names before they are ever typed.

---

## 5. EN/FR blending

### 5.1 Per-token language ID

Do not run a general language detector per token on the hot path. `lingua` (Apache-2.0) is accurate on short text by its own benchmarks but costs hundreds of milliseconds per detection in its tables; `whatlang` is faster (~tens of ms) but still far too slow and not meant for single words ([lingua 1.8.0](https://docs.rs/crate/lingua/latest)). Instead:

- **Lexicon membership** does most of the work: each word ID carries two bits (in EN list, in FR list). Words in both ("chat", "pour", "comment", "son", "on", "a", "car", "fin", "main", "pain", "coin") are "ambiguous".
- **Window estimate:** keep a running estimate `p_fr` from the last ~8 tokens: EN-only token → pull toward 0, FR-only → toward 1, ambiguous/unknown → no change, with exponential forgetting (α ≈ 0.5 per token so the estimate flips within 2–3 words when the user switches language mid-sentence). Also seed from the active keyboard layout (AZERTY → prior 0.7 FR) and from the per-app history (Discord channel X is 90 % FR).
- **Char n-gram model for unknown tokens only:** two tiny 3-gram letter models (EN, FR) trained from the word lists weighted by frequency, plus a "neither" background. ~30 KB each. Output is used as a protection signal (4.2) and to choose which error-model substring table applies. Cost: a few hundred nanoseconds.

### 5.2 Joint candidate space

Candidates come from one combined SymSpell index built over the union of EN and FR forms (the word ID's language bits tell you which). Score with a **mixture LM**: `P(c | ctx) = (1 − p_fr) · P_en(c | ctx) + p_fr · P_fr(c | ctx)`, where a candidate not in a language's vocabulary gets that LM's unknown-word probability. This naturally prefers "école" in a French window and "echo" in an English one for the same typo, without two passes and without ever hard-switching.

Rules that follow from "never correct a valid French word into English or the reverse":

- A typed token that is a valid word in **either** language is known → untouched (no real-word correction, section 2.2). "Pain" in an English sentence stays "pain". "Chat" in French stays "chat".
- A **non-word** candidate list is filtered by language plausibility: drop candidates from the language with mixture weight < 0.1 unless the candidate is also a word in the other language or the typed form is distance 1 from it and nothing in the dominant language is within distance 2. This stops "teh" from becoming "thé" in an English sentence and "jamis" from becoming "James" in a French one.

### 5.3 French accent restoration

Two different problems hide here:

**(a) Non-word → accented word.** "ecole", "deja", "etre", "ca", "francais", "tres", "apres", "voila", "eleve", "etait", "etais". The unaccented form is not a French word (and, for most, not an English word either), so this is ordinary non-word correction with a dedicated, cheap generator: the **accent-skeleton index** (`strip_accents(word) → [words]`) built from the French lexicon. If the skeleton maps to exactly one frequent word, correct with high confidence. If it maps to several ("eleve" → "élève", "élevé", "élevée"?) pick by LM only if the odds are ≥ 10:1, else leave. Careful cases: "ca" is also an abbreviation and an English token (CA, "ca." for circa) — only fix when `p_fr > 0.5`. "tres" is Spanish; same rule. Classical studies reach very high accuracy on this task (Yarowsky 1994; Spriet & El-Bèze 1997 report 99.31 % on news text with a POS n-gram), but mostly on clean text where the hard part is case (b) ([Yarowsky 1994](https://aclanthology.org/1994.vlc-1.2); [French accent prediction, WTIM 2011](https://preview.aclanthology.org/fix_video/W11-3507.pdf)).

**(b) Real word → accented real word.** `a/à`, `ou/où`, `la/là`, `du/dû`, `sur/sûr`, `des/dès`, `mur/mûr`. Both forms exist; only context decides. This is real-word correction and gets the real-word rules:

- Default **off** except for pairs the user turns on; show the list in settings with a one-line example each.
- When on: correct only if `P_lm(acc | ctx) / P_lm(plain | ctx) ≥ 100` **and** a hand left-context rule agrees. For `a/à`: previous token in {`il`, `elle`, `on`, `qui`, `ça`, `cela`, `y`, `n'`, `m'`, `t'`, `l'`, `s'`} → "a" (leave); previous token in {`va`, `vais`, `vas`, `vont`, `allez`, `allons`, `jusqu'`, `grâce`, `quant`, `face`, `suite`} or sentence start → "à" (correct). No rule fires → leave. For `ou/où`: previous token is a noun/determiner context and next token starts a clause (`il`, `elle`, `je`, `on`, `les`, `nous`) → "où"; between two noun phrases → "ou"; else leave. (Grammalecte's own rules are a richer source of these patterns; they are GPL-3, so read them for ideas, do not copy them, see section 7.)
- Correct **late**: only at the next boundary after the word *after* the ambiguous one, because the right context is what disambiguates. This is a one-word delay and only for these pairs; it needs the injector to be able to replace the previous-but-one word, which is fine as long as the user has not moved the caret.
- Everything above is subject to revert learning like any other pair. Two reverts of `a → à` and the engine stops touching it.

Honest expectation: (a) is a clear win and nearly free. (b) will catch the easy cases (sentence-initial "A Paris" → "À Paris", "il y a" stays) and must refuse the rest.

---

## 6. Capitalisation

### 6.1 Sentence starts

Capitalise the first letter of the first word after `.`, `!`, `?`, `…`, or a newline **unless**:

- The previous "sentence end" is an abbreviation: `e.g.`, `i.e.`, `etc.`, `vs.`, `Mr.`, `Dr.`, `St.`, `No.`, `cf.`, `p.`, `pp.`, `env.`, `M.`, `Mme.`, `ex.`, `c.-à-d.`, or any single letter followed by a period (initials), or a token containing a digit (`3.14`, `v2.`). Keep this list in the user-editable dictionary file.
- The previous token looks like a URL, email, path, or code (`.rs`, `.exe`, `foo.bar()`).
- The field is a URL bar, terminal, code editor, or password field (flag from the window module).
- The word already has any capital letter (leave existing capitals alone, always).
- The newline came in a chat app where lines are messages but the user's previous message ended without punctuation and this is a continuation (heuristic: if the previous line ended without punctuation and the new line starts with a lowercase conjunction `and`, `but`, `et`, `mais`, `ou`, don't capitalise). Keep this behind a setting.
- The word is in a **FR lowercase list** and the window is French: days (`lundi`…`dimanche`), months (`janvier`…`décembre`), nationality adjectives and language names (`français`, `anglais`, `américain`…). Note the FR rule is subtle: nationality **nouns** are capitalised (`un Français`), adjectives and language names are not (`le français`, `une voiture française`). At sentence start all of these are capitalised anyway, so the rule only matters mid-sentence: **never** capitalise them mid-sentence in French, and **do** capitalise `Monday`, `January`, `French` mid-sentence in English when `p_fr < 0.3` and the word is lowercase (this is a real-word, case-only correction; keep it under the ≥ 10:1 LM rule and make it switchable).
- After a colon: not in English, not in French (FR puts a space before the colon; do not capitalise after it).

### 6.2 English "I"

Capitalise a lone lowercase `i` and the forms `i'm`, `i've`, `i'll`, `i'd` when `p_fr < 0.5` and the token is a whole word. Never in French (`i` is not a French word, but `-i` endings and lists like `i)` exist; the whole-word check handles it).

### 6.3 ALL-CAPS and acronyms

Leave any token with ≥ 2 capitals untouched (hard gate). If the user typed an entire sentence in caps, never touch anything in it. If the Caps Lock state is on (the hook can read it), do no casing changes at all.

### 6.4 Names and protected shapes

Protect any token with internal capitals, digits, underscores; URLs, emails, paths, code-ish tokens, `@handles`, `#tags`; and any token the user has typed capitalised mid-sentence before (counted like 3.6, promote after 2 sightings). A token capitalised mid-sentence is also never lowercased.

### 6.5 Forced casing

From the user dictionary (`iOS!`) and from learned casing (3.6): if the token, compared case-insensitively, equals an entry with forced casing and is not already in that casing, replace it. Exception: do not touch it if the whole token is ALL-CAPS and longer than the entry's capitals (the user is shouting).

---

## 7. Data sources and licenses

The app is a personal tool, but the user publishes their code on GitHub, so plan for a public repo. Split data into **ship** (bundled in the installer or downloaded on first run) and **build-only** (used to produce derived tables; the derived tables are what ship).

| Source | What | License | Ship or build? |
|---|---|---|---|
| **SCOWL / en_US Hunspell** (wordlist.aspell.net, en-wl/wordlist) | EN word list; en_US is "derived from SCOWL size 60"; current release 2026.02.25 | MIT-like for the combined work; components BSD-compatible; older packages still carry LGPL notices ([SCOWL repo](https://www.github.com/kevina/wordlist); [Hunspell readme](https://wordlist.aspell.net/hunspell-readme/)) | **Ship** (as compiled FST + attribution). Use size 70 to get more real words and fewer "unknown" false alarms; keep size 80+ out (too many junk words) |
| **en_GB Hunspell** (Marco Pinto) | British spellings | LGPL (v3 per the extension); mixed BSD/MIT/LGPL in distro metadata ([LibreOffice extension](https://extensions.libreoffice.org/extensions/english-dictionaries)) | Ship with the LGPL text, or derive the GB variants from SCOWL's own en_GB-ise flavour (MIT-like) and avoid LGPL entirely. Prefer the latter |
| **Grammalecte / Dicollecte fr_FR** (Classique, Moderne, Réforme 1990, Toutes variantes) | FR Hunspell dictionary | MPL-2.0 (Arch, Gentoo packaging, downstream projects) ([hunspell-fr Arch](https://archlinux.org/packages/extra/any/hunspell-fr)); Grammalecte the grammar checker is GPL-3 — different thing ([Grammalecte add-on](https://addons.mozilla.org/en-CA/firefox/addon/grammalecte-fr)). I could not fetch the upstream license page today **[unverified at source]** | **Ship** the unmunched list with the MPL notice. MPL is file-based; a data file under MPL inside an MIT app is fine as long as the file keeps its notice. Use "Toutes variantes" so both `évènement` and `événement` are known |
| **Lexique 3.83** (lexique.org) | ~140 000 FR forms with lemma, POS, gender/number, frequency per million from books and films | README says CC BY-SA 4.0 ([README-Lexique](http://www.lexique.org/databases/Lexique383/README-Lexique.txt)); Lexique 4 also CC BY-SA 4.0 ([lexique.org](http://www.lexique.org/)) | **Ship** a derived frequency table (word → fpm) as a separate data file under CC BY-SA 4.0 with attribution. Also use its POS column at build time for the capitalisation and accent rules |
| **SUBTLEX-US** (Ghent) | 74 286 EN words, 51 M-word subtitle corpus ([SUBTLEX-US overview](https://www.ugent.be/pp/experimentele-psychologie/en/research/documents/subtlexus/overview.htm)) | No license text on the page; paper says "freely available for research purposes" **[unclear for a shipped app]** | **Build-only**, or avoid and use wordfreq instead |
| **SUBTLEX-FR** (via lexique.org) | FR subtitle frequencies | Same uncertainty as above | Build-only; Lexique 3.83's film frequencies cover the same ground under a clear license |
| **wordfreq** (rspeer) | Multi-source word frequencies for EN and FR (and many others), data frozen at ~2021 because of AI-generated web text ([SUNSET.md](https://github.com/rspeer/wordfreq/blob/master/SUNSET.md)) | Code MIT; data files CC BY-SA 4.0 with required credit to SUBTLEX etc. ([wordfreq on PyPI](https://pypi.org/project/wordfreq)) | **Ship** (derived tables, CC BY-SA 4.0 file). Frozen is fine for us: 2021 vocabulary is what we want. Simplest single source for both languages |
| **OpenSubtitles (OPUS)** | Huge EN and FR conversational text for n-grams | No clear license; OPUS asks for links/citations and does not own the text ([OPUS OpenSubtitles](https://opus.nlpl.eu/OpenSubtitles/en&/v2018/OpenSubtitles)) | **Build-only** for counting n-grams, if at all. Derived counts are probably fine but the base is grey; prefer Leipzig + Wikipedia |
| **Leipzig Corpora Collection** | Sentence corpora EN/FR (news, web, Wikipedia), 10k–1M sentences each | Download corpora: CC BY (the usage page also says CC BY-NC in a general statement; ambiguous) ([Terms of usage](https://wortschatz.uni-leipzig.de/en/usage)) | **Build-only** for n-grams. Our derived LM is a transformation; attribute anyway |
| **Wikipedia dumps** EN/FR | Text for n-grams | CC BY-SA 4.0 | Build-only; attribute. Good for names and modern vocabulary, bad for conversational style; mix at ~30 % |
| **Google Books Ngrams** | Massive EN/FR 1–5-grams | CC BY 3.0 ([AWS Open Data](https://registry.opendata.aws/google-ngrams/)) | Build-only, optional. Books style is formal; filter to years ≥ 1990. Heavy (hundreds of GB raw). Probably skip for v1 |
| **Birkbeck / Holbrook misspelling corpora** (Mitton, OTA) | 36 133 misspellings of 6 136 words (Birkbeck); Holbrook with error frequencies | CC BY-NC-SA 3.0 ([OTA record](https://llds.phon.ox.ac.uk/llds/xmlui/handle/20.500.14106/0643?show=full); [Mitton's page](https://dcs.bbk.ac.uk/~roger/corpora.html)) | **Evaluation only**, never ship (NC). Also note it is mostly school children's spelling errors, not typing errors |
| **Wikipedia "Lists of common misspellings / For machines"** | ~4 000 EN misspelling → correct pairs | CC BY-SA 3.0 (site license) ([Wikipedia:LCM](https://wikipedia.com/wiki/Wikipedia:LCM)) | Evaluation, and optionally ship as replacement rules (CC BY-SA file) |
| **Norvig / Aspell test sets** (spell-testset1/2) | Classic EN sets; Aspell's page scores suggesters on them ([Aspell test](https://aspell.sourceforge.net/test/cur/)) | Public, unclear license | Evaluation only |
| **WiCoPaCo** (LIMSI) | FR Wikipedia revision corrections: 72 493 non-word and 74 100 real-word errors ([Max & Wisniewski 2010](https://preview.aclanthology.org/setup/L10-1571)); HF mirror has no license field ([fraug-library/wicopaco](https://huggingface.co/datasets/fraug-library/wicopaco/blob/main/README.md?code=true)) | Unstated; underlying text is Wikipedia CC BY-SA | **Evaluation only** |
| **GitHub Typo Corpus** (Hagiwara & Mita) | 350k edits, 15+ languages incl. FR; published "under GitHub's Acceptable Use Policies", texts follow their repos' licenses ([repo](https://github.com/mhagiwara/github-typo-corpus)) | No single license | **Evaluation only**; it is real **typing** errors, which is exactly our case |
| **Shah & de Melo typo datasets** (typo.nlproc.org) | Synthetic context-aware typos with QWERTY model | Check site | Evaluation / training the edit model |
| **nlprule** | LanguageTool grammar rules in Rust | Code MIT/Apache-2.0; rule binaries LGPL-2.1, no spellcheck ([nlprule](https://docs.rs/crate/nlprule/0.5.2/source/README.md)) | Not needed for v1 |

**Sizes [estimate — measure when building]:**

| Artefact | Disk | RAM |
|---|---|---|
| EN forms (SCOWL 70 + GB variants, ~200k) in `fst` | ~1.5 MB | mmap, ~1.5 MB |
| FR forms (unmunched Grammalecte toutes variantes, ~600k–900k) in `fst` | ~5–8 MB | mmap |
| Unigram frequencies (u16 log fpm per word ID, ~1 M IDs) | 2 MB | 2 MB |
| Bigram hash table (10 M entries × 8 bytes) | 80 MB | 80 MB (mmap, pages touched on demand) |
| SymSpell delete index, distance 2, prefix 7, over the top ~300k forms by frequency; distance 1 over the rest | 100–150 MB | same |
| Accent-skeleton index (FR) | 3 MB | 3 MB |
| Char 3-gram LID models | 100 KB | 100 KB |
| Keyboard tables, rules, confusion sets | < 100 KB | — |
| Personal data (dictionary, learned, event log) | KB–MB | KB |
| **Total** | **~200–250 MB on disk, compressible to ~80 MB for download** | **~250–300 MB resident worst case; less with mmap** |

With 62 GB of RAM this is fine. If it matters, drop SymSpell distance 2 to the top 100k forms (most distance-2 corrections are to frequent words anyway) and the index falls to ~30–50 MB.

---

## 8. Evaluation

### 8.1 Building the test set

Four files, each a list of `(context_before, typed, expected, tags)`:

1. **EN typing errors (~2 000):** from the GitHub Typo Corpus (English, single-token edits, edit distance ≤ 2, filtered to natural-language files like README/docs), plus Norvig's sets for coverage, plus 300 that you generate with the Shah & de Melo-style keyboard model from clean Leipzig sentences (QWERTY **and** AZERTY variants).
2. **FR typing + accent errors (~2 000):** WiCoPaCo non-word errors (edit distance ≤ 2), plus accent-stripped sentences from Leipzig FR (strip accents from random words; the gold is the original), plus generated keyboard typos on AZERTY.
3. **Mixed EN/FR sentences (~500):** hand-written and LLM-generated (section 9) sentences that switch language mid-way, with one injected typo each, and a matching clean copy.
4. **Names and invented words (~3 000 tokens, must stay untouched):** WoW names (from the user's SavedVariables and public wiki lists), the user's project names (Mosaic, BridgeControl, MKO…), fictional character names from the user's roleplay documents, plus 500 LLM-invented plausible fantasy names, each embedded in EN and FR sentences, at sentence start and mid-sentence, with and without prior mention in the "window text".

Plus a **clean corpus** (~50 000 words of the user's real past writing, Discord exports, documents) where the only acceptable output is no change. The user's own text is the most important file because it has their names, their style, and their mix.

Also replay logs: once the app runs, the event log becomes the best test set (typed, corrected, reverted). Re-run new engine versions against the log weekly.

### 8.2 Metrics

- **False-correction rate (FCR)**: wrong changes per 1 000 words on the clean corpus and on the names file. This is the headline number.
- **Name-mangling rate**: corrections applied to tokens in file 4, per 1 000 name tokens. Reported separately for "first sighting, no window text" (the hard case) and "seen before".
- **Correction precision**: of the corrections made on files 1–3, the share that equal the gold.
- **Correction recall**: of the gold typos in files 1–3, the share fixed.
- **Meaning-change count**: hand-labelled subset of wrong corrections where the result is a valid word with a different meaning. Should be ~0.
- **Latency**: p50 / p99 / max of the engine call per boundary, measured in-process with `Instant`, on the 9800X3D, with the LM and indices warm. Also cold (first call after start).

### 8.3 Targets

| Metric | v1 target | Stretch |
|---|---|---|
| FCR on clean user text | ≤ 1.0 / 1 000 words | ≤ 0.3 |
| Name-mangling, seen-before | 0 | 0 |
| Name-mangling, first sighting | ≤ 5 / 1 000 names | ≤ 2 |
| Correction precision (EN, FR) | ≥ 97 % | ≥ 99 % |
| Correction recall (distance-1 typos of words ≥ 4 letters) | ≥ 70 % | ≥ 85 % |
| Correction recall (all typos) | ≥ 50 % | ≥ 65 % |
| Accent restoration (a) non-word cases | precision ≥ 99 %, recall ≥ 90 % | — |
| Accent (b) real-word pairs, when enabled | precision ≥ 98 %, recall whatever that allows | — |
| Latency p99 | ≤ 0.5 ms | ≤ 0.2 ms |
| Latency max | ≤ 2 ms | — |

Recall is deliberately low. The brief says precision matters far more. For comparison, Aspell's own suggester gets the right word first only 58.7 % of the time on the hard Norvig/Aspell sets ([Aspell test](https://aspell.sourceforge.net/test/cur/)); those sets are full of severe misspellings that an autocorrector should refuse to touch anyway.

### 8.4 Tuning

Treat `τ_base`, the protection weights, and the edit costs as parameters. Grid-search or coordinate-descent them against: maximise recall subject to FCR ≤ target and name-mangling ≤ target. Then freeze. Later, fit the protection weights by logistic regression on the real event log (label: reverted = 1, accepted = 0). Keep the hand-set weights as a prior; the log will be small.

---

## 9. Where an LLM via BridgeControl helps (offline only)

BridgeControl proxies ChatGPT in the cloud. Latency is hundreds of ms, so never on the keystroke path, and **privacy is a real concern**: the event log is literally what the user types. Rules: opt-in; send only tokens and short contexts (≤ 5 words), never full documents; strip anything that matches an email/URL/number; show the user what will be sent in a review window before the first run; let them exclude apps (password managers, banking) entirely.

Jobs, all scheduled (e.g. nightly, or when idle for 10 minutes, or on demand from the tray):

1. **Classify unknown frequent tokens** from the last week: `{token, 3 short contexts, app}` → `{class: name | invented | typo | abbreviation | foreign, suggested_correction?, confidence}`. The engine then: names/invented → propose adding to the lexicon (auto-accept if confidence high and the user enabled auto-accept); typo → propose a `typed => intended` rule if the same typo recurs ≥ 3 times. Everything proposed shows up in a "Suggestions" list; one click accepts, one rejects.
2. **Review reverts**: for each reverted correction, ask why it was wrong (name? valid FR word? ambiguity?) and propose a rule or threshold change. Humans then decide. This is how the protection weights get better without heavy statistics.
3. **Generate synthetic data**: fantasy names in the user's style for the names test set; mixed EN/FR sentences; typo-injected sentences for AZERTY; confusable-pair sentences for `a/à` with gold labels. Cheap, and it fixes the small-test-set problem.
4. **Propose dictionary casing** for CamelCase/brand tokens the user types inconsistently (`bridgecontrol`, `BridgeControl`, `Bridgecontrol`) → `BridgeControl!`.
5. **Explain a correction** on demand: the user right-clicks a learned entry or a recent correction in the UI and asks "why?". Nice to have.

Use JSON-mode responses, validate strictly, and never let an LLM output change engine behaviour without passing through the same personal-dictionary files the user can edit. Treat LLM output as data, not commands.

---

## 10. Recommended engine design

### 10.1 Data structures (all read-only after load, except the personal tables)

- `Lexicon`: `fst::Set` over all EN+FR forms (lowercased NFC; also a second small set of case-sensitive forms for words whose dictionary casing matters). Word ID = `fst` ordinal (use `fst::Map` with the ID as value). Side arrays indexed by ID: `lang_bits: u8`, `unigram_logp_en: u16`, `unigram_logp_fr: u16`, `flags: u8` (proper-noun in dictionary, abbreviation, FR-lowercase-class, etc.).
- `SymSpellIndex`: `HashMap<u64 /*hash of delete string*/, SmallVec<[u32; 4]>>` built offline and serialised flat; loaded with mmap and a custom open-addressing layout so there is no deserialisation cost. Prefix length 7, max distance 2 for the frequent subset, 1 for the rest.
- `AccentIndex`: `HashMap<u64 /*skeleton hash*/, SmallVec<[u32; 2]>>` for FR.
- `BigramLm`: open-addressing table keyed by `(w1 << 32 | w2)`, values `u8 logp, u8 backoff`, separate for EN and FR (or one table with language bit in the key). Unknown-word penalties per language.
- `CharLid`: two `[u16; 27*27*27]` log-prob arrays.
- `KeyboardModel`: `[[u8; 64]; 64]` cost matrix per layout, indexed by a compact key code; built from the adjacency lists at startup.
- `Personal`: `HashMap<String, Entry>` for user dictionary + learned words (with casing, source, counts, timestamps); `HashMap<(String, String), PairStats>` for pairs (accept/revert/self-correct with decayed counts); `HashSet<String>` session lexicon; `HashMap<AppKey, HashSet<String>>` per-app lexicons; a ring buffer of the last 512 tokens typed per window.
- `WindowTextCache`: `HashSet<u64>` of token hashes for the foreground window, replaced atomically (an `ArcSwap`-style pointer swap, hand-rolled with `AtomicPtr` or a `Mutex` taken for nanoseconds) by the UIA thread.
- `EventLog`: append-only file writer on its own thread fed by a channel.

### 10.2 Pipeline at a word boundary, with latency budget

| Step | Work | Budget |
|---|---|---|
| 0 | Hook delivers boundary; engine gets `(prev2, prev1, typed, boundary_char, typing_stats, window_key, layout, caps_lock, field_kind)` | — |
| 1 | Normalise typed (NFC, strip surrounding quotes/brackets) | 1 µs |
| 2 | Hard gates (shape, field kind, personal/session/app lexicon, window text) | 3 µs |
| 3 | User replacement rules (`typed => intended`) → apply and return | 1 µs |
| 4 | Lexicon lookup (`fst` get). Known → casing checks only (sentence start, `I`, forced casing, FR lowercase list) → return | 2 µs |
| 5 | Unknown: compute `protect` soft signals (needs char-LID, session counts, prev token class) | 5 µs |
| 6 | Accent-skeleton candidates (FR) | 2 µs |
| 7 | Doubled-letter collapse and split-word candidates | 10 µs |
| 8 | SymSpell deletes (distance ≤ 2 → up to ~200 delete strings for a 10-letter word with prefix 7), hash probes, OSA verification | 50–300 µs **[estimate]** |
| 9 | Score ≤ 20 candidates: keyboard edit cost + personal pair prior + mixture bigram LM | 20–60 µs |
| 10 | Decision with `τ(protect, len)`; emit `Correct(from, to)` or `Leave` | 1 µs |
| 11 | Post: record event to channel; arm Backspace-undo if corrected | 1 µs |
| **Total** | | **~0.1–0.4 ms typical; p99 under 0.5 ms** |

Run the engine on the hook's thread only if steps are guaranteed non-blocking (they are: no I/O, no locks held by slow threads). Otherwise hand off to a dedicated real-time-priority thread via a lock-free channel and let the injector apply the change; the injector note decides. Either way nothing here allocates on the hot path except the candidate `SmallVec`s; pre-size them.

### 10.3 Memory footprint

~250–300 MB resident worst case, ~120 MB if SymSpell distance 2 is restricted to the top 100k forms (section 7). Most of it is mmap'd and demand-paged, so the working set is smaller. The personal tables are kilobytes.

### 10.4 What to build first

1. **Offline build pipeline** (Python or Rust, run once): unmunch SCOWL 70 + Grammalecte → word lists; join with wordfreq/Lexique frequencies; emit `fst`, unigram arrays, accent index, SymSpell index, char-LID; count bigrams from Leipzig EN/FR + Wikipedia samples; emit bigram tables. Keep every license file next to its output.
2. **Engine library crate** with a pure function `decide(ctx) -> Decision` and no Windows dependencies, so it can be unit-tested and benchmarked with `cargo bench` against the test files from section 8. Hard gates + lexicon + SymSpell + keyboard model + bigram scoring + the protection score with hand weights.
3. **Evaluation harness** and the four test files. Get FCR and name-mangling down before touching anything else.
4. **Personal model**: dictionary file, learned file, session lexicon, pair stats with decay, revert logic, Backspace-undo, confident-use promotion. Event log.
5. **Window-text cache and per-app lexicons** (needs the UIA module).
6. **French accent (a)**, then capitalisation rules, then the opt-in accent (b) pairs with the one-word delay.
7. **Importers** (SavedVariables, documents).
8. **BridgeControl offline jobs** and the Suggestions UI.
9. Only then: consider trigrams, English confusion sets, and fitting weights from the log.

---

## 11. Open questions

1. **Grammalecte dictionary license at the source.** Packaging metadata says MPL-2.0 everywhere, but the upstream page did not load today. Confirm from the `.oxt` or the Grammalecte site before shipping the unmunched list.
2. **Real memory of the SymSpell index** for ~900k French forms. Hunspell's French affixes generate a lot of verb forms; if the index is > 300 MB, restrict distance 2 to the frequent subset as planned, or index lemmas + the most frequent inflections only.
3. **`fst` Levenshtein automaton construction time** at distance 2 in Rust on this machine. If it is < 100 µs with the parametric-DFA crate, it could replace SymSpell and save ~100 MB. Benchmark both.
4. **Whether to correct at all on the first sighting of a capitalised, confident unknown word that is one transposition from a common word** (the "Thorne/throne" case). The design above corrects and relies on undo. The alternative, "never correct capitalised unknowns", costs recall on `Teh`, `Adn` at sentence start. A middle path: never correct capitalised unknowns of ≥ 6 letters; do correct short ones. Decide with the user and the test set.
5. **UIA availability per app.** Discord, browsers, WoW chat, and terminals expose very different amounts of text through UI Automation. The protection score degrades gracefully without it, but the "seen on screen" signal is the strongest one, so measure coverage early (other note).
6. **SUBTLEX terms.** Unclear for non-research use; avoid by using wordfreq and Lexique, which have clear CC BY-SA 4.0 terms.
7. **Replacement timing for the one-word-delayed FR accent pairs** when the user keeps typing fast or moves the caret. Needs an injector contract.
8. **Where the per-token language estimate should live** (engine or hook) and whether the ghost-text engine shares it. Probably one shared "typing context" struct.

---

## Sources

- SymSpell Rust ports: [symspell_rs README (MIT, Wolf Garbe)](https://docs.rs/crate/symspell_rs/6.7.5/source/README.md), [symspell 0.5.2](https://docs.rs/crate/symspell/latest), [symspellrs](https://docs.rs/crate/symspellrs/latest)
- `fst`: [docs](https://docs.rs/crate/fst/latest), [Levenshtein automaton source](https://docs.rs/crate/fst/0.4.4/source/src/automaton/levenshtein.rs), [Index 1,600,000,000 Keys with Automata and Rust](https://blog.burntsushi.net/transducers), [fuzzies](https://docs.rs/crate/fuzzies/0.4.2)
- Edit distance crates: [strsim](https://docs.rs/crate/strsim/latest), [triple_accel](https://docs.rs/triple_accel), [bk-tree](https://docs.rs/crate/bk-tree/latest), [b-k-tree](https://lib.rs/crates/b-k-tree)
- Hunspell in Rust: [spellbook](https://docs.rs/crate/spellbook/latest), [hunspell-rs](https://docs.rs/crate/hunspell-rs/0.3.2/source/README.md), [spellkit (ISpellChecker)](https://docs.rs/crate/spellkit/0.4.0)
- Language ID: [lingua 1.8.0](https://docs.rs/crate/lingua/latest)
- LM: [KenLM data structures](https://kheafield.com/code/kenlm/structures/), [kenlm-rs](https://docs.rs/crate/kenlm-rs/latest), [tongrams](https://docs.rs/crate/tongrams/latest)
- Error statistics and models: [Damerau–Levenshtein distance (Wikipedia)](https://en.wikipedia.org/wiki/Damerau%E2%80%93Levenshtein_distance), [Brill & Moore 2000](https://aclanthology.org/P00-1037/), [Whitelaw et al. 2009](https://aclanthology.org/D09-1093/), [Shah & de Melo 2020, Correcting the Autocorrect](https://arxiv.org/abs/2005.01158), [Wilcox-O'Hearn 2014, Detection is the central problem](https://arxiv.org/abs/1408.3153), [Jurafsky & Martin, spelling slides](https://web.stanford.edu/~jurafsky/slp3/slides/6_Spell.pdf)
- French accents: [Yarowsky 1994](https://aclanthology.org/1994.vlc-1.2), [French accent prediction, WTIM 2011](https://preview.aclanthology.org/fix_video/W11-3507.pdf)
- iOS / SwiftKey behaviour: [Macworld](https://www.macworld.com/article/220598/how-to-make-ios-autocorrect-work-for-you.html), [MakeUseOf](https://www.makeuseof.com/tag/fix-bad-autocorrect-entries-train-iphone-spell-properly/), [iMore: reset keyboard dictionary](https://imore.com/how-to-reset-iphone-keyboard-dictionary), [Six Colors wish list](https://sixcolors.com/post/2019/11/wish-list-edit-ioss-autocorrect-dictionary/), [Microsoft SwiftKey: undo autocorrect on backspace](https://support.microsoft.com/en-us/topic/how-to-use-undo-autocorrect-on-backspace-8fe9c0f2-03f4-44fd-8b57-385bf0580593)
- Data and licenses: [SCOWL repo](https://www.github.com/kevina/wordlist), [English Hunspell readme](https://wordlist.aspell.net/hunspell-readme/), [LibreOffice English dictionaries](https://extensions.libreoffice.org/extensions/english-dictionaries), [hunspell-fr (Arch)](https://archlinux.org/packages/extra/any/hunspell-fr), [Grammalecte add-on (GPL-3, grammar checker)](https://addons.mozilla.org/en-CA/firefox/addon/grammalecte-fr), [Lexique 3.83 README](http://www.lexique.org/databases/Lexique383/README-Lexique.txt), [lexique.org](http://www.lexique.org/), [SUBTLEX-US overview](https://www.ugent.be/pp/experimentele-psychologie/en/research/documents/subtlexus/overview.htm), [wordfreq SUNSET.md](https://github.com/rspeer/wordfreq/blob/master/SUNSET.md), [wordfreq on PyPI](https://pypi.org/project/wordfreq), [OPUS OpenSubtitles](https://opus.nlpl.eu/OpenSubtitles/en&/v2018/OpenSubtitles), [Leipzig terms of usage](https://wortschatz.uni-leipzig.de/en/usage), [Google Books Ngrams on AWS](https://registry.opendata.aws/google-ngrams/), [nlprule](https://docs.rs/crate/nlprule/0.5.2/source/README.md)
- Evaluation corpora: [Birkbeck corpus (OTA)](https://llds.phon.ox.ac.uk/llds/xmlui/handle/20.500.14106/0643?show=full), [Mitton's corpora page](https://dcs.bbk.ac.uk/~roger/corpora.html), [Wikipedia:Lists of common misspellings](https://wikipedia.com/wiki/Wikipedia:LCM), [Aspell test results](https://aspell.sourceforge.net/test/cur/), [Norvig spell-testset1](https://www.github.com/bluddy/ocaml_spellcorrector/blob/master/spell-testset1.txt), [WiCoPaCo (LREC 2010)](https://preview.aclanthology.org/setup/L10-1571), [WiCoPaCo HF mirror](https://huggingface.co/datasets/fraug-library/wicopaco/blob/main/README.md?code=true), [GitHub Typo Corpus](https://github.com/mhagiwara/github-typo-corpus), [GitHub Typo Corpus paper](https://arxiv.org/abs/1911.12893v1)
