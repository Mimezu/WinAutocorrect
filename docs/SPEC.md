# WinAutocorrect: spec

Version 0.1, 2026-12-03. Working name. This turns the five research notes in `docs/research/` into decisions.
Each section says what we build and why. The notes hold the evidence and the sources.

| Note | Covers |
|---|---|
| [01-windows-input](research/01-windows-input.md) | Keyboard hook, injection, text-field detection, caret, overlay, hotkeys |
| [02-correction-engine](research/02-correction-engine.md) | Typos, accents, capitals, EN/FR, names, learning, data, evaluation |
| [03-prediction-ml](research/03-prediction-ml.md) | Ghost text and the neural network question |
| [04-product-ux](research/04-product-ux.md) | Competitors, interaction design, full option list, privacy |
| [05-house-style-and-reuse](research/05-house-style-and-reuse.md) | Mosaic/WowHelper UI rules, code to reuse, crates, layout |

---

## 1. What it is

A Rust tray app that is always running. While it is on, it watches what you type in any text field of any app. When you finish a word, it fixes typos, missing accents and capitals, in English and French, in the same sentence. It never touches names, acronyms or invented words. It learns from you on the fly: undo one of its corrections twice and it never makes it again. It can show the next words as faint ghost text that you accept with one key. A hotkey translates the current French sentence into English in place. It must add no lag you can feel, and it must never get in the way of a shortcut.

The goal: clearly better than the iPhone keyboard. The research says the way to get there is (1) real bilingual handling with no language switch, (2) names that are never touched, (3) learning you can see and edit, (4) only ever changing the word you just finished.

## 2. The rules every part obeys

1. **No lag.** The hook callback does almost nothing (target < 50 µs). Only one real key is ever delayed: the space or punctuation that triggers a correction, for ~6–11 ms (measured in M0). Keys typed during that moment are held and replayed in order.
2. **Never change the meaning.** v1 corrects only non-words, and only the word just finished. A valid English or French word is never changed into another word. The single exception is opt-in: French accent pairs like a/à, and only with very strong context.
3. **Names are sacred.** These are never corrected: anything with internal capitals, digits, symbols or apostrophes inside; ALL-CAPS; any word seen in the window you're typing in; anything you've typed before or that is in your lists. When in doubt, it leaves the word alone.
4. **Never steal a key.** A key with Ctrl, left Alt or Win held always passes through. AltGr is text, not a shortcut. The accept keys are taken only while a suggestion is visible, so they work normally the rest of the time. The app's own hotkeys are registered with `RegisterHotKey`, so a clash fails loudly instead of silently.
5. **Off where it could hurt.** Password fields (always), password managers, elevated windows, remote desktop/VMs, IME composition, and anything it can't identify as a text field. Terminals and code editors are off by default, one click to enable.
6. **Backspace undoes.** If the very next key after a correction is Backspace, exactly what you typed comes back.
7. **Nothing leaves the PC** except the text you send with the translate hotkey (to BridgeControl, which then goes to ChatGPT). Raw keystrokes are never stored.

## 3. The big decisions

| Question | Decision | Why |
|---|---|---|
| How to see keys and change text | `WH_KEYBOARD_LL` hook on its own high-priority thread; `SendInput` with `KEYEVENTF_UNICODE` (one atomic call per correction) | Works in every app, incl. WoW (WowHelper proves the hook and paste there). A TSF text service would mean a DLL in every process, admin registration, and "switching input method". Not for v1 (01 §4) |
| How to know you're in a text field, and what's around the caret | UI Automation on a separate COM thread: focused element type, IsPassword, text before the caret, visible text, caret rectangle | The path Grammarly uses. Chrome exposes native UIA since Chrome 138. Never on the key path (01 §3, §5) |
| How to correct | A deterministic noisy-channel engine: combined EN+FR lexicon, SymSpell candidates, keyboard-aware edit costs, bigram context, behind a strict "leave it alone" score | Sub-millisecond, explainable, tunable to near-zero false corrections (02 §10) |
| **Build a neural network from your typing?** | **No, not one trained from scratch on your text.** Yes, a **frozen pretrained small model** for prediction (v2: Qwen3-0.6B via llama.cpp), **personalised by your own n-gram model and vocabulary**, not by retraining | You type ~1–2 M words a year. Google's smallest keyboard model needed 600 M sentences. Instant learning belongs to a personal n-gram/trie (learns a name the first time, costs µs, never invents words). Fluency comes from the frozen model. Gmail Smart Compose mixes the two the same way (03 §0, §6) |
| Is it the fastest way, and can it work? | The fastest part (n-gram) handles every keystroke. The model runs on its own thread after a short pause. **Measured in M0:** a 4-word suggestion takes 113 ms on the CPU or 20 ms on the 7900 XT (Vulkan), using 0.8–0.9 GB RAM. With an n-gram draft checked by the model in one pass, it's ~21 ms on the CPU | Ghost text appears after a 300 ms pause anyway, so 113 ms is invisible. A real laptop is still unmeasured (expected 200–350 ms). If that's too slow: Q4 weights, or v3, our own 30–50 M model run by hand, WowHelper-style |
| Can the model correct too? | Only as a veto or tie-breaker among the engine's own candidates, at word boundaries, within 40 ms. It never invents a correction | Keeps corrections safe and predictable (03 §5) |
| BridgeControl's role | Translation hotkey; offline background jobs (classify unknown frequent words as name / invented / typo; suggest list entries for you to approve). Never per keystroke, never prediction | It's cloud-backed: hundreds of ms or more, and private text would leave the PC (04 §2.3) |
| UI | Mosaic's settings design and theme, WowHelper's tray and overlay code, egui 0.36 + winit 0.30 + windows 0.62 | Your house style (05) |

## 4. Architecture

```
 keyboard ─► [1 Hook thread] ──bounded channel──► [2 Engine thread] ──► SendInput (corrections, accepts)
              WH_KEYBOARD_LL                      word buffer, dead-key composer,
              ToUnicodeEx (flag 0x4)              correction engine, learning store,
              swallows: accept key while          n-gram predictor, hold-and-replay
              ghost visible, correction                  ▲          │
              boundary, held keys                        │          ▼
                                     ContextSnapshot ────┘   [4 UI thread] tray, overlay
 [3 Context thread] (COM, UIA) ─────────────────────────────►  (ghost text, marks, pills),
  focus/caret events, text-field tier,                          egui settings window
  password check, text around caret,
  visible words of the window, caret rect      [5 Predictor thread] frozen LM (v2), KV cache per window
                                               [6 Network thread]   BridgeControl (translate, offline jobs)
                                               [7 Writer thread]    encrypted saves (DPAPI)
```

### 4.1 Tiers by app capability (01 §9.1)

| Tier | When | Correction | Ghost text | Context |
|---|---|---|---|---|
| 1 Full | UIA says editable, has TextPattern, not password | Yes, checked against UIA before and after | At the caret | Visible text + text before caret |
| 2 Blind | Editable but no text exposed, or only a Win32 caret | Current word only, conservative | At the caret if known | None |
| 3 Game | Per-exe opt-in plus a "chat is open" signal | Current word, high confidence only | None or a fixed strip | None |
| 0 Off | Everything else | No | No | No |

WoW is Tier 3, off by default (the hook comes out while it is in front). **"Correct via link"** (built in M2, [WOW-LINK.md](WOW-LINK.md), [M2-wow](research/M2-wow.md)): the WinAutocorrect Link addon paints an 11-cell strip at the game's top-left saying which kind of edit box has the keyboard, plus a check of its text. The app corrects only while the strip shows a chat or plain box with the word it typed. No strip, a code box, a `/command` or a mismatch → no correction. Still to see in the game: whether WoW accepts `KEYEVENTF_UNICODE` text (paste is the fallback).

Rules measured in M0 ([M0-context](research/M0-context.md)):
- **Games are decided by process before any UIA call.** UIA is never touched while a game is in front: WoW exposes nothing and stalls every UIA call for 50–270 ms.
- **Chromium/Electron need the ARIA role.** Read `AriaRole`/`AriaProperties` in the same cached call. Rules:
  - ARIA `readonly=true` → Tier 0.
  - A `Document` whose ARIA role is `textbox` is editable, even when ValuePattern says read-only. Discord's message box is like this.
  - A `Document` whose ARIA role is `document` is the page → Tier 0.
  - A Document is Tier 1 only while it has keyboard focus.
- **TextPattern2 is missing** in Chrome/Edge address bars and in Electron apps. There the caret is the end of the selection range.
- **Warm-up:** the first UIA call to a newly focused app takes 10–50 ms, and Chromium's tree can be empty for the first ~100 ms. Re-query once before calling a field Tier 0.

### 4.2 Latency budget

| Step | Budget |
|---|---|
| Hook callback | Measured: p50 2.3 µs (12 µs when decoding), p99 ~190 µs, max 548 µs. 1 ms ceiling. A marked probe key (key-up of VK 0xE8) detects a removed hook; reinstalling is clean |
| Engine after each letter | ≤ 1 ms. It pre-computes "would I correct this?" so the boundary is a lookup |
| Correction at a boundary | One `SendInput`; costs ~300–360 µs per injected event, so a 3-letter fix holds real keys for p50 6.3 ms, p99 10.5 ms (200/200 trials correct, incl. 5 ms bursts). **Hold must span the whole SendInput call**: releasing early scrambled 7/26 bursts. Abort at 40 ms. Inject as few events as possible (only the differing tail of the word) |
| Correction engine itself | p50 ~0.1–0.4 ms, p99 ≤ 0.5 ms |
| UIA check of the word | Measured warm: 0.2–0.4 ms (XAML), 1.9–3.6 ms (Chromium) for 200 chars before the caret. Started at the last letter, off the key path. Not back in time = no correction (strict) |
| Context read (window words) | ≤ 20 ms warm, after a focus change and on idle, never per key. One text range (`DocumentRange.GetText`, 8–10 ms for ~2,000 words in Discord). **Never `GetVisibleRanges` on Documents**: 0.9–1 s in Discord |
| Ghost text | Shown after a 300 ms pause, ≤ 50 ms after that or skipped. Hidden on the next key, within one frame |
| CPU when idle | 0 frames drawn, no timers |

### 4.3 Your keyboard

You use **US-International** (and US). Its `' " ` ^ ~` keys are dead keys, so the hook must decode them without breaking them in the target app. Always call `ToUnicodeEx` with flag `0x4` (don't touch the kernel dead-key state) and compose dead keys ourselves (01 §2.2).

M0 ([M0-keys](research/M0-keys.md)): with flag 0x4, all 127 US-International cases passed (don't, l'été, naïve, où, every AltGr character). With flag 0, 110 of them corrupted the app.

Two rules for the composer:
- **The dead-key state is shared with the app.** Flag 0x4 only stops us writing to it, so `ToUnicodeEx` sometimes returns the already-composed letter. Accept that result as is.
- **Don't compose with Unicode (NFC) rules.** They're wrong for 17/80 pairs (`'` + c is ç on this layout, not ć). At startup, learn each layout's own table with a flag-0 pass on a private key state (~6 ms).

A dead key followed by another dead key gives both characters, with no chaining. Typing accents is awkward on this layout. That makes **accent repair** (ecole → école, ca → ça, deja → déjà) one of the most valuable features for you. The app also supports AZERTY and Canadian layouts from the active `HKL`.

## 5. Correction engine (02)

Runs at each word boundary (space, punctuation, Enter) on the word just finished:

1. **Hard gates.** Stop, no change, if the word: has digits, `_ @ # / \ :`, an inner `.` or `'`, internal capitals, or is ALL-CAPS; is in your lists, the session list, the app's lexicon, or the window's visible words; is in code, backticks or quotes; follows a title (Mr, Dr, Mme, Lord); is ≤ 2 letters.
2. **Your rules.** `typed => intended` entries apply first.
3. **Known word.** Combined EN+FR `fst` lexicon. If known: casing only (sentence start, English "I", your forced casing, French lowercase days/months/nationalities). Done.
4. **Unknown word.** Candidates: SymSpell (distance 2 only for words of ≥ 5 letters, distance 3 for words of ≥ 6 letters with nothing closer), French accent skeleton, doubled letters, split words ("thequick").
5. **Score.** Keyboard edit cost (layout-aware, plus your learned typo pairs) × bigram context mixed across EN and FR by a running per-window language estimate.
6. **Decide.** Correct only if the best candidate wins by a margin that **rises with the protection score** (§6.3). At protection ≥ 0.6, no distance-2 fixes. At ≥ 0.85, no fixes at all.

v1 has no real-word correction (form/from). Detecting those is the hard problem and the main source of wrong fixes (02 §2.2). French a/à, ou/où come later as an opt-in, needing ≥ 100:1 odds plus a context rule.

**Added in M1** ([M1-engine](research/M1-engine.md) §6):
- **Elisions are split before the gates:** `l'ecole` → `l'` + `ecole`, so accent repair works after l', d', qu'…
- **Cross-language accent rule.** A word valid only in English becomes its French accented sibling (`c'est ca` → ça, `tres` → très, `quand meme` → même, `the` → thé) when all of these hold:
  - the context is strongly French (P(fr) ≥ 0.8);
  - the sibling is ≥ 10 fpm and ≥ 5× more frequent in French;
  - the French model, bigram included, favours it ≥ 50:1.

  "ca. 1900", "that meme" and "la la land" stay.
- **French skeleton exclusivity:** a non-word whose accent skeleton is a French word becomes that word when P(fr) ≥ 0.2, with no SymSpell competition.
- **Lowercase only:** distance-2 and split-word fixes apply to lowercase words only.
- **More hard gates:** words frequent in the n-gram corpus but missing from the dictionaries; hyphenated compounds whose parts are words; `nosuggest` words are never offered.
- **Capitalised unknowns of ≥ 6 letters at a sentence start** carry a strong protection weight, a tuned middle path (closes decision 4).

**Capitals:** sentence starts, "I"/"I'm" in English, THe → The, accidental Caps Lock. Never after "e.g.", URLs or code. Existing capitals are never lowered.

**Data that ships** (licenses checked, 02 §7): SCOWL size 70 (EN, MIT-like), Grammalecte fr_FR "all variants" (MPL-2.0, confirm at source), wordfreq and Lexique 3.83 frequencies (CC BY-SA 4.0, credited). Bigrams are built from Leipzig and Wikipedia. Evaluation-only sets: Birkbeck, WiCoPaCo, GitHub Typo Corpus. About 200–250 MB on disk and ≤ 300 MB RAM, mostly memory-mapped. It can be cut to ~120 MB.

**Quality targets** (02 §8): wrong changes ≤ 1 per 1,000 words of your real text (stretch 0.3). Names you've used before: 0 mangled. Brand-new names: ≤ 5 per 1,000. Correction precision ≥ 97 %. Recall on single-edit typos of words of 4+ letters ≥ 70 %. Recall is deliberately the lowest priority.

**M1 result** (2026-12-04, 24,756 test rows/words, with the language hint off):

| Metric | Result | Target |
|---|---|---|
| Wrong changes | 0.32 per 1,000 words | ≤ 1 |
| Names seen before | 0 of 1,427 | 0 |
| First-sighting names | 3.4 per 1,000 | ≤ 5 |
| Precision | 97.2 % | ≥ 97 % |
| Recall, single-edit words of 4+ letters | 74.6 % | ≥ 70 % |
| Accent precision / recall | 99.3 % / 71.7 % | |
| Latency p99 / max | 0.18 ms / ~2 ms (first touch of a mapped page) | ≤ 0.5 ms / ≤ 2 ms |

All targets met.

"Near-word" names (one edit from a common word, like Thorne/throne) are reported apart: 15–18 % of them get changed on first sighting. That's the known limit, bounded by Backspace undo and revert learning.

Your own WoW names score 10.4 per 1,000 on first sighting (short names one letter from a common word, like a Jeff or Smith lookalike). So M2 offers, at first run, to import names from your WoW SavedVariables. Imported names pass the hard gate.

**M2 result** (2026-12-04, live on this PC, [M2-live](research/M2-live.md)): 11/12 test sentences right in Notepad and in a Chromium text box (the miss is the 80 % French rule's caution); undo and learning across restarts; the on/off shortcut; password boxes untouched; the game rule removes the hook; the WoW link 6/6 with a stand-in game (corrects in a chat box; leaves code boxes, commands, a missing or stale strip alone). Idle: 0 ms CPU in 30 s, 14 MB. Corrections hold keys 2–7 ms. 184 tests.

## 6. Learning

### 6.1 From your reverts

- **Backspace as the very next key** (within 5 s) restores exactly what you typed, separator included, and suppresses that correction for the session.
- **An undo counts only if you keep the word** (decided 2026-12-06): Backspace stops that change for the session at once, but it counts as "keep as typed" only when you go on to the next word with the restored word untouched. If you edit the restored word instead (your typo was a typo too), nothing is kept: the app only notes the fix you wrote by hand (typo → your word) as a hint for next time. The corrected word itself is never marked wrong.
- **2 reverts** of the same correction, at any time → learned permanently as "keep as typed". A small toast says so: "Learned: 'MKO' stays as you type it. Undo". The number is a setting (1–5).
- Also counted as a revert: deleting the corrected word and retyping the original. So is choosing Revert in the tray's Recent corrections.

### 6.2 Your words and spellings

- ~~**Confident use:** an unknown word typed unchanged 3 times across 2+ sessions joins your dictionary with its casing.~~ **Dropped 2026-12-06 (your decision):** typing alone teaches nothing; a word becomes yours only when you undo its correction (the reverts above) or put it in your list. Fast typing was no proof: `tyo` was learned that way.
- **Your casing:** after 2 sightings, "BridgeControl", "iOS", "WoW" are kept that way (only outside code-like tokens).
- **Your fixes:** if you fix the same typo the same way 3 times, it offers to add the rule.
- **Explicit lists**, plain text, editable in the app or by hand:
  - `word`: never correct
  - `Word!`: always this casing
  - `typed => intended`: always replace
- **Learned words page:** search, kind, source (reverted twice / typed 3× / imported / manual), count, last seen, edit, delete, export.

### 6.3 Names by context: lore, characters, projects

A **protection score** combines cheap signals (02 §4.2):

- **Toward "leave it":** capitalised mid-sentence; typed confidently; seen earlier this session; **visible in the current window** (strongest, near-certain); in the app's lexicon; nearest word 2+ edits away; would change the first letter; far-key substitution; invented-looking shape.
- **Toward "fix it":** typed hesitantly; looks strongly like EN/FR; follows "the/le/une".

Plus:

- **Window words:** the context thread keeps a set of word hashes from the focused window's text, and from your own last ~500 words typed there, so a name that has scrolled away is still protected.
- **Per-app and topic lexicons:** words learned in `Wow.exe` + Discord + your story document can be grouped as "WoW / roleplay" and protect each other.
- **Imports:** names from WoW SavedVariables (`.lua`, read-only), story documents (`.txt/.md/.docx`), any text file. You see the list before saving. Each import is removable as a group.

The honest limit: a brand-new invented word that is exactly one transposition from a common word ("Thorne" / "throne"), typed once at sentence start in a fresh window, can't be told from a typo locally. The design makes that one mistake cheap: Backspace restores it, the session remembers it, and the second time it's permanent. Open decision 4 offers a stricter option.

## 7. Prediction: ghost text (03, 04 §2.3)

- **What:** the rest of the current word + up to 4 words, never past the end of the sentence. Faint (the field's text colour at ~50 %), host font when known, clipped to the field.
- **When:** after a 300 ms pause, only when the caret is at the end of the text, only above a calibrated confidence. Never off topic: candidates are biased to your vocabulary and the words on screen. It never proposes a capitalised or unknown word you've never typed and that isn't on screen.
- **Accept:** your idea, **double-tap Space**, accepts it all. The first space passes through normally. A second space within 350 ms, while the ghost is visible, is swallowed and the suggestion inserted. Also **Right arrow** = accept all and **Ctrl+Right** = accept one word (Copilot convention). These keys do nothing at the end of a text anyway, so taking them costs nothing. Tab is opt-in. Esc is never swallowed. Every key is remappable.
- **Hide:** any other key (passes through), click, caret move, focus change, 8 s idle.
- **Off by default** in terminals, code editors, address/search bars and spreadsheets.
- **Where the ghost is drawn:** WowHelper's layered, click-through, no-activate overlay at the caret rect (UIA → `OBJID_CARET` → `GUITHREADINFO`). No caret found → no ghost. An optional chip bar is the fallback.
- **Built first (2026-12-06): the suggestion bubble.** Instead of ghost text, a small card under the caret with up to three words, the first in the accent: the end of the word being typed (2+ letters typed, 2+ added) or, after a space, the next word. **Tab** takes the highlighted word (the first at first); **Shift+Tab** moves the highlight to the next word (wrapping; only with 2+ words). Both are swallowed only while the card shows for the very last key, so they keep their usual job everywhere else. A tap of **Ctrl** (harmless in every app), Esc, any other key, a click, a focus change or 4 s idle make it go. Ranked by the bigram model plus the user's phrases (global and per app, §11); shown only when the best is likely enough. Off in games, WoW, code, address bars and password fields. Settings: Suggestions (its own page), where the keys can be changed: → or Tab or → to take, Shift+← → or Shift+↑ ↓ (both ways) or Off to choose. Docs: APP.md §13, ENGINE.md §9. Ghost text stays the plan below.
- **Engine:**
  - v1: personal word n-gram (orders 1–4, Kneser-Ney) per app + recency cache, seeded with general EN+FR counts. Shows next words only at p ≥ 0.6.
  - v2: + Qwen3-0.6B (Apache-2.0, real French, exact KV rollback on Backspace) through `llama-cpp-2`. Mixed as α·n-gram + (1−α)·model (α ≈ 0.3–0.4), with a logit bias toward your words and the window's words, and temperature calibrated from your accept/reject log. A visible "neural off" toggle. Measured in M0 ([M0-bench](research/M0-bench.md)):
    - **Main path:** the n-gram drafts the words, and the model checks the whole draft in one pass: 21 ms for 4 tokens on the CPU, versus 113 ms to generate 6 tokens one by one.
    - **Hardware:** the CPU is the default and always works. One pass costs ~16 ms (memory-bound: 8 threads for reading context, 4–8 for generating, never 16). A discrete GPU is detected and offered in one click: Vulkan is 5–30× faster. Its one-time ~1.5 s setup runs in the background.
    - **Correction veto:** fits the 40 ms budget only as one batched pass over all candidates (~25–30 ms on the CPU).
  - Later, only if the logs justify it: a nightly LoRA adapter (evaluate before swapping), or our own small model.

## 8. Translation hotkey (04 §2.4)

- **Text:** the selection if there is one, else the current sentence (from our buffer, confirmed by UIA when possible).
- **Direction:** auto (FR → EN, or EN → FR when the text is English). Shift reverses it.
- **Progress:** a small "Translating…" pill at the caret. Esc cancels. Timeout 10 s.
- **Replace:** in one paste, clipboard saved and restored, so the host's Ctrl+Z is one step. Backspace right after restores the original. Focus changed meanwhile → the result is dropped.
- **Model:** BridgeControl `/v1/chat/completions`, `gpt-6-luna` (forced fast in BridgeControl), effort low. Names and your protected words are marked "do not translate".
- **BridgeControl down:** the text is never touched. A toast with Retry.

## 9. Control: on/off, tray, apps, hotkeys

- **Tray:**
  - Icon states: on, off, paused, incognito, problem.
  - Left click: toggle. Middle click: pause 1 h.
  - Right-click menu: On/Off, Pause 15 min / 1 h / until tomorrow, Off in *this app*, Incognito, Recent corrections, Learned words, Settings, Quit.
- **Start with Windows:** the HKCU `Run` key launches `WinAutocorrect.exe --tray`. Neither existing app has autostart, so this part is new.
- **Per-app rules** by product name from the exe's version resource, falling back to the exe name and window class (Battle.net runs from a renamed `temp_… (1).exe` while it updates). Optional title or control type. First match wins. Modes: Off / Correct only / Predict only / Both.
  - Shipped defaults: games off (full unhook while in front), password managers, RDP/VMs, File Explorer (rename boxes, paths), Windows Search and the Start menu. Terminals and IDEs off but one click to enable.
  - The app key is the product name, except generic ones shared by many programs ("Microsoft® Windows® Operating System", Java, Python, Electron): then the exe.
  - "Pick a window" fills the rule.
  - After you toggle it off 3 times in the same app, it offers a rule.
- **Hotkeys.** Not Ctrl+Alt+letter: that is AltGr+letter, which types characters on US-International (Ctrl+Alt+T = þ) and on AZERTY. Defaults are Ctrl+Shift+Alt chords whose AltGr+Shift meaning is empty on your layouts. A first-run check confirms that: for each chosen combo, ask `ToUnicodeEx` whether it types a character in any installed layout.
  - Proposed: toggle = Ctrl+Shift+Alt+K, translate = Ctrl+Shift+Alt+G, undo last correction = unset (Backspace covers it).
  - Checked 2026-12-03 with `ToUnicodeEx`: K and G type nothing with Ctrl+Alt(+Shift) on US-International, US, French AZERTY, Canadian French and Canadian Multilingual. T types þ/Þ and A, E, Z type á, é, æ on US-International.
  - Also avoid WowHelper's Ctrl+Shift+F9–F12.

## 10. Settings window

Mosaic's design, trimmed: a modal window with a 220 px sidebar of pages and a search over every option. Cards per group, one row per option (label + one line on the left, control on the right). A dot on every changed option (click to reset). Reset section / Reset all. Changes apply live, no OK button. Version at the bottom. Dark palette, one purple accent (#8b6fd4), Segoe UI, Fluent icons, 140 ms motion, 0 frames idle (05 §1).

Pages: **General · Correction · Languages · Names & words · Prediction · Translation · Apps · Shortcuts · Privacy & data · Advanced**. The full option list with defaults is in 04 §3. **Advanced** shows engine health live (hook time avg/max, queue depth, memory). It can auto-disable the app if the hook gets slow: zero lag, proved on screen.

## 11. Privacy (04 §4)

- **Never stored:** raw keystrokes or field text. The word buffer lives in memory for the current field only.
- **Stored, encrypted with DPAPI (your Windows account):** settings, your lists, learned pairs with counts, word n-gram counts for suggestions (`phrases.dat`: which word followed one or two words, kept once for all apps and once per app, because a Slack message is not a Word document; pruned and capped), per-app rules. Phrases come only from finished text (a sentence once the next one starts, a chat line sent, a field left), only from runs of known words, never in incognito, password or code fields, and correction never reads them: a phrase never protects a typo.
- **Recent corrections:** 50 single-word pairs, in memory only by default.
- **Never learned:** tokens that look like passwords or keys (16+ characters mixing case, digits and symbols).
- **Incognito** (tray and shortcut, automatic in InPrivate/Incognito windows): it still works, but learns and keeps nothing.
- **Network:** only the translate hotkey and the offline jobs talk to BridgeControl. The Privacy page counts requests and words sent. No telemetry. Debug logs never contain typed text.

## 12. Project layout and reuse (05 §2, §4)

`src/` in the family's shape: pure modules first, Windows layers behind `#[cfg(windows)]`.

- `engine/` (buffer, correct, dict, lang, learn, context, predict): **a pure crate with no Windows dependency**, unit-tested and benchmarked.
- `sys/`: hook, inject, caret, uia, hotkey, http, clip, autostart, single, diag.
- `overlay.rs`, `tray.rs`, `bridge.rs`.
- `ui/`: gfx, theme, settings, pages, toasts.
- `tools/`: Python for the data pipeline, evaluation and training.

**Copy as is:** Mosaic `sys/hotkey.rs`, `sys/http.rs` (WinHTTP), `sys/secret.rs` (DPAPI), `sys/diag.rs` (hang watchdog + minidump), its settings store pattern (serde JSON in `%LOCALAPPDATA%\WinAutocorrect`, atomic writes, writer thread) and its `publish-v3.ps1` release/rollback scheme. WowHelper `log.rs` and single-instance handling.

**Adapt:** WowHelper `tray.rs` (add TaskbarCreated, drop the 500 ms timer), `overlay.rs` (ghost text), `ui/gfx.rs` (D3D11 painter, shaders compiled in build.rs like Mosaic), the hook patterns from Mosaic `kbhook.rs` / WowHelper `voice.rs`.

**New:** caret ladder, UIA context thread, Unicode injection with hold-and-replay, the dead-key composer, autostart.

**Crates:** the egui/winit/windows/serde/parking_lot/crossbeam set is already in your cargo cache. To add: `fst`, `smallvec`, `unicode-normalization`, `memmap2`, and for v2 `llama-cpp-2`. Cargo is online; 05 §3.3 has the `Cargo.toml` skeleton.

`llama-cpp-2` (M0 finding): 0.1.161 doesn't build here yet, because it runs bindgen, which needs libclang. Two fixes:
- add the VS Build Tools component "C++ Clang Compiler for Windows" and set `LIBCLANG_PATH`, or
- use the next release, which ships pre-generated bindings (upstream PR #1111).

When shipping, use its `dynamic-backends` feature (one CPU DLL per instruction set, picked at run time). Otherwise it runs SSE2-only kernels everywhere. Vulkan needs the Vulkan SDK on the build machine.

## 13. Roadmap

Each milestone ends with something you can run.

| # | Milestone | Done when |
|---|---|---|
| **M0** | **Spikes**: measure what the notes estimated (scratch binaries). Automated runs done 2026-12-03, see [M0-results](research/M0-results.md); hands-on checks pending | Numbers recorded for: dead-key matrix on US-International with flag `0x4`; Unicode injection + hold-and-replay ordering in Chrome, Discord, Word, Notepad, **WoW chat**; UIA read latency + caret rect per app; overlay drawn at the caret; `llama-bench` Qwen3-0.6B on this PC; the hotkey layout check |
| M1 | **Engine crate** + data pipeline + evaluation harness | The targets of §5 met on the test files and on a sample of your own writing. **Test files: met 2026-12-04** ([M1-engine](research/M1-engine.md)). Your own writing: still to measure (`data/eval-private/clean_user.txt`) |
| M2 | **Resident app**: hook, engine thread, injector, context thread, tray, autostart, toggle hotkey, per-app rules, Backspace undo, revert learning, word lists, core settings pages. **Built 2026-12-04** ([APP.md](APP.md), live tests [M2-live](research/M2-live.md)), plus the WoW link, the WoW name import and the data download | Daily use for a week with no lag complaint and no broken shortcut. **Your week starts now** |
| M3 | **Names depth**: window words, per-app lexicons, importers, Learned words page, Recent corrections | 0 mangled names you've used before, in a week of use |
| M4 | **Translation hotkey** | A French sentence replaced in < 2 s, with undo, in your main apps |
| M5 | **Ghost text v1** (n-gram) + overlay + accept keys | You keep it on; acceptance rate and show rate logged |
| M6 | **Ghost text v2**: frozen Qwen3-0.6B + mixer + correction veto | Acceptance beats v1 on your log; no lag added |
| M7 | Optional: BridgeControl offline jobs (name / typo classifier, list suggestions), nightly LoRA, own small model, uiAccess build for elevated windows | Only if the logs show the need |

**Building it with Fable agents:** M0's spikes are independent: hook/dead keys, injection/WoW, UIA/caret/overlay, llama-bench. They can run as parallel agents, each writing numbers into `docs/research/`. M1's data pipeline and the engine crate can also run in parallel once the data format is fixed. M2 onward touches shared files, so one writer at a time.

## 14. Open decisions for you

The spec picks a default for each. Change any of them.

1. **English spelling:** Canadian (default, from your home location), US, or UK?
2. **Accept keys:** double-tap Space + Right arrow + Ctrl+Right (default), or something else (Tab, End)?
3. **Correction mark:** a faint 1-second underline under a corrected word (default), or silent (Backspace still undoes)?
4. ~~Brand-new capitalised names at a sentence start~~: settled in M1 as a tuned weight. Capitalised unknowns of 6+ letters at a sentence start are strongly protected; short obvious typos are still fixed.
5. **Prediction from day one:** n-gram first, then the local model in M6 (default), or the local model from M5?
6. **French typography** (non-breaking space before `; : ! ?`): off (default)?
7. **Sync of learned words** to a folder or git repo, or strictly local (default)?
8. **Name:** keep "WinAutocorrect" or pick a real one before the repo goes public?
9. ~~**Where the engine data is downloaded from** on another computer~~ **Decided 2026-12-05:** the repo is public and the package (`pack-data`, 30.7 MB) is the assets of its `data` release; an empty `data_url` means that release. Licenses checked: SCOWL (MIT-like), Grammalecte (MPL-2.0), wordfreq and Lexique (CC BY-SA 4.0), Leipzig downloaded corpora (CC BY 4.0); every license text ships in the package.
