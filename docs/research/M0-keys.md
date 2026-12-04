# M0 · keys spike: the keystroke path, measured

2026-12-03, Windows 10 Home 22H2, Ryzen 7 9800X3D, rustc 1.99, `windows` 0.62. Layouts: US-International (HKL `0xF0010409`, primary) and US (`0x04091009`). Also installed on this PC (seen in `GetKeyboardLayoutList`): French AZERTY `0x040C040C`, Canadian Multilingual Standard `0xF0201009`, Canadian French `0x10091009`.

This note replaces the guesses in [01-windows-input](01-windows-input.md) §2.1–2.5 and §10 (questions 3, 5, 6) with numbers. Raw output of every run is under `spikes/keys/results/` (`run-all.md` is the complete reference run).

**Status.** The core runs on US-International are complete: dead-key matrix, 200 correction trials, 50 undo trials, hook timing, hook-loss probe, SendInput cost. Not run yet (the user was playing WoW, which kept taking the foreground; every run stopped itself as designed): the matrix against a *separate-process* window, the AZERTY and Canadian Multilingual matrices, and half of the manual-mode self-test. Section 6 says exactly how to run them.

---

## 1. What was built

`spikes/keys/` (own crate, edition 2024, `opt-level = 3`, `cargo build --release --offline` works from the local cache). ~1,900 lines:

| File | What |
|---|---|
| `hook.rs` | `WH_KEYBOARD_LL` on its own thread (above-normal priority, bare message loop; install/uninstall by thread message). The callback: QPC timestamp, classify by `dwExtraInfo` marker, track modifiers itself (AltGr = right Alt; the key state passed to `ToUnicodeEx` then sets Ctrl+Alt), decide swallow/hold, `ToUnicodeEx` with flag `0x4` (or `0` in the "break it" mode), push a 48-byte struct to an mpsc channel. Timing histograms only; no content kept. 40 ms hold safety valve. |
| `decode.rs` | **Learns the layout from itself** at startup (6–10 ms): every key × {plain, Shift, AltGr, AltGr+Shift} through `ToUnicodeEx`; dead keys (ret < 0) and their full composition table (dead then base, flag 0, on a worker thread). The composer the engine runs over the hook's flag-0x4 output. Reverse map char → keys for scan-code typing. |
| `engine.rs` | Engine thread: word model, composer, one-word lexicon {teh → the}, correction = one `SendInput` [Backspace×n, word as `KEYEVENTF_UNICODE`, space], hold-and-replay (spinlock-serialised drain of held keys, replayed with a REPLAY marker), Backspace undo. |
| `inject.rs` | `INPUT` builders: Unicode text, vk events, scan-code events (test typing), replay events. Markers: `MARK_OURS` (ignored by the model), `MARK_REPLAY` (real typing, never held again), `MARK_TEST` (real typing in every respect), `MARK_PROBE`. |
| `testwin.rs` | The target: top-level window + multi-line EDIT on its own thread with `TranslateMessage` (composes dead keys like any Win32 app). Layout activation only on that thread. Also `keys.exe target` to host it in a second process. |
| `auto.rs` | The automated runs. **Every `SendInput` is preceded by `GetForegroundWindow() == our window`; otherwise the run stops and names the window that is in front.** Resumable: finished matrix modes and finished trials are saved in `results/state/`. |
| `manual.rs` | `keys.exe manual`: `RegisterHotKey(Ctrl+Shift+Alt+K, MOD_NOREPEAT)`, four injection methods in rotation, prints the foreground process, never logs typing. `--selftest` fires the real hotkey into our own window. |
| `clip.rs`, `qpc.rs` | WowHelper's clipboard pattern; QPC + lock-free histogram (0.1 µs bins). |

---

## 2. Dead-key matrix on US-International (complete: 127 cases × 3 modes)

Each case: the keys are injected as scan codes (as a keyboard would send them), 12 ms apart, into the EDIT; the EDIT text is read back with `WM_GETTEXT`; the engine's decoded stream is compared with it. Three modes: hook unhooked (Windows' truth), hook on with `ToUnicodeEx` flag `0x4`, hook on with flag `0`.

**Result: flag 0x4 = 127/127 pass (app text intact in 127, decoded stream equal in 127). Flag 0 = 17/127 (only the AltGr cases survive; every dead-key case corrupts the app's text).**

| dead key | + a e i o u y c n | + A E I O U Y C N | + Space | + t / s | + same dead key | + other dead key |
|---|---|---|---|---|---|---|
| `'` (') | á é í ó ú ý **ç** 'n | Á É Í Ó Ú Ý **Ç** 'N | ' | 't 's | '' | '^ |
| `"` (Shift+') | ä ë ï ö ü ÿ "c "n | Ä Ë Ï Ö Ü "Y "C "N | " | "t "s | "" | "^ |
| `` ` `` (`) | à è ì ò ù `y `c `n | À È Ì Ò Ù `Y `C `N | ` | `t `s | `` | `^ |
| `^` (Shift+6) | â ê î ô û ^y ^c ^n | Â Ê Î Ô Û ^Y ^C ^N | ^ | ^t ^s | ^^ | ^` |
| `~` (Shift+`) | ã ~e ~i õ ~u ~y ~c ñ | Ã ~E ~I Õ ~U ~Y ~C Ñ | ~ | ~t ~s | ~~ | ~^ |

The cell is what Windows types (hook off); flag 0x4 reproduced every cell both in the app and in our decoded stream. With flag 0, the app got the dead key doubled and no composition: `^`+`a` → `^^a`, `'`+`e` → `''e`, `don't` → `don''␠t`, `naïve` → `na""ive`, `Ê` → `^^E`.

AltGr (all pass in both modes): AltGr+e é, +a á, +i í, +o ó, +u ú, +, ç, +n ñ, +y ü, +p ö, +q ä, +s ß, +5 €, +[ «, +] », +/ ¿, +1 ¡. Windows generates the fake left-Ctrl for an injected right-Alt scan code too; tracking "right Alt down ⇒ set Ctrl+Alt in the key state" decoded every AltGr character. **US-International has no `œ`** (`VkKeyScanEx` returns −1; the manual mode skips it and says so).

Words typed as the user types them: `don't` = d o n ' Space t, `l'été` = l ' Space AltGr+e t AltGr+e, `ça`, `naïve`, `où`, `Ê`: all pass with 0x4.

### 2.1 What the matrix changed in our understanding (the surprises)

1. **The kernel dead-key state is shared, and flag 0x4 only stops `ToUnicodeEx` from *writing* it; it still *reads* it.** Timeline for `^` then `a`: hook sees `^` → ret −1 (spacing `^`), state untouched; the app's `TranslateMessage` then sets "pending ^" in the kernel; hook sees `a` → `ToUnicodeEx(0x4)` returns **`â`** already composed (the app then processes `a`, gets `â`, clears the state). My first composer composed again and produced `^â` (the first run, `results/run-matrix.md`, 17/132). The composer that passes 127/127 handles both orders: if the hook's call returns a character that is a composition output of the pending dead key (or the dead char itself, or ret 2 = "both chars"), the kernel resolved it; otherwise (the app has not processed the dead key yet: a sub-millisecond burst, or a slow app) compose from the layout table. The hook thread and the app thread were in the **same process** in this run; whether the state is also shared *across processes* is the first thing the pending separate-process run answers (§6). Either way the composer is correct.
2. **The research note's "accent → combining mark → NFC" rule is wrong for this layout in 17 of 80 pairs.** `'`+c gives **ç** (NFC: ć); `'`+n, `^`+c, `^`+y, `~`+e/i/u/y, `"`+Y and their capitals do **not** compose on US-International (NFC would give ń ĉ ŷ ẽ ĩ ũ ỹ Ÿ). Use the layout's own table, learned with `ToUnicodeEx` flag 0 on a worker thread at startup and on every layout change (6 ms, 56 compositions here). Never a hand table.
3. **Dead key followed by a dead key emits both spacing characters and clears the state** (`''`, `^^`, `'^`…, ret 2). No chaining, the second one does not become pending.
4. **Flag 0 from the hook thread really does destroy the app's dead keys** (the Firefox/Espanso folklore holds), even though the hook thread never touches `TranslateMessage`: the state is per session (or at least per process), not per thread. In the flag-0 run the EDIT also swallowed 9 consecutive cases entirely (`~`+U … `~`+Shift+E typed nothing), i.e. flag 0 can leave the app's input in a stuck state.

---

## 3. Correction with hold-and-replay (complete: 200 trials)

"teh␠cat␠" typed as scan codes with randomised gaps (8–20 ms; every 5th trial a 5 ms burst). The engine arms on "teh", the hook swallows the Space, the engine sends **one** `SendInput` of 14 events (3× Backspace down/up + "the␠" as 8 Unicode events), then drains and replays whatever the hook held, then releases the hold.

| | result |
|---|---|
| Pass (EDIT = "the cat " and decoded stream = "the cat ") | **200/200** (160/160 at 8–20 ms, 40/40 at 5 ms) |
| Hold duration (hook sees Space → hold released) | **p50 6.3 ms, p90 8.8 ms, p99 10.5 ms, max 11.1 ms** |
| of which: engine wake-up (hook → engine thread) | p50 9 µs, p99 68 µs, max 644 µs |
| of which: the `SendInput` call itself (14 events) | p50 6.2 ms, p99 9.7 ms, max 10.8 ms |
| Keys held during the hold and replayed in order | 169 trials: none; 31 trials: 2 events (the `c` down+up); 0 late replays, 0 aborts |
| Backspace undo (50 trials, pause 5–60 ms after the correction) | **50/50** restore "teh "; undo hold p50 6.8 ms, max 9.1 ms. A Backspace *not* right after a correction stays a plain Backspace (pass). |

**The whole hold is the `SendInput` call.** Measured separately (`results/run-probe.md`), `SendInput` costs **~300 µs per event on this PC with our hook *uninstalled*** (1 event 119 µs, 8 events 2.1 ms, 32 events 9.6 ms) and ~360 µs per event with our hook on (our hook adds 60–90 µs per event). Each injected event is dispatched synchronously to every low-level hook thread in the session; this PC runs at least WowHelper's (plus whatever Discord/pad/etc. install). The research note's "typical hold well under 5 ms" is therefore false here for anything but a 2-letter word: a 3-letter correction is 6 ms, an 8-letter word (34 events) would be ~13 ms. Still under the 40 ms abort, but the spec budget must change (§5).

### 3.1 Early release does not work: `SendInput` is not atomic against other input

Hypothesis tested with `--early`: release the hold as soon as the hook sees the first event of our own `SendInput` (the kernel should then serialise everything behind our block, per the `SendInput` docs' "not interspersed" promise). 132 trials before WoW took the foreground: **125/132; all 7 failures are 5 ms bursts (19/26), and every failure reads `thec␠at␠` or `thce␠at␠`**: the real `c` (itself injected by the test thread's `SendInput`) landed between our Unicode events. Hook timeline of trial 14 (µs from trial start):

```
19499.6  Boundary  vk 20 down  correct teh→the      ← Space swallowed, HOLDING=1
19602.7  Ours      vk 08 down                       ← first Backspace: hook released the hold here
 …       Ours      vk 08 ×6, vk E7 (VK_PACKET) ×6
25147.5  Ours      vk E7 down                       ← our last char (the space) going down
25178.9  Real      vk 43 down  c                    ← real key, interleaved with our block
25571.2  Real      vk 43 up
25622.1  Ours      vk E7 up
```

So the documented atomicity of one `SendInput` call does **not** hold against input injected from another thread (the docs claim it does for "other calls to SendInput" too; a real keyboard may or may not be serialised, untested). Hold-and-replay must cover the entire `SendInput` call, as the full-hold design does (200/200). Early release hold times, for the record: p50 93 µs, p99 268 µs, max 309 µs: that is what the hold *would* cost if injection were atomic.

---

## 4. Hook callback timing (complete)

QPC around the whole callback, over the reference run (9,730 callbacks, excluding the deliberate slow-probe sleeps of §5):

| | p50 | p90 | p99 | p99.9 | max |
|---|---|---|---|---|---|
| All callbacks | 2.3 µs | 17 µs | 119 µs | — | — |
| Callbacks that decoded (`ToUnicodeEx` inside) | 12 µs | 97 µs | 186 µs | 495 µs | 548 µs |
| The `ToUnicodeEx(0x4)` call alone (1,806 calls) | 5.7 µs | 92 µs | 157 µs | 523 µs | 526 µs |
| `ToUnicodeEx(0)` alone (252 calls) | 3.8 µs | 90 µs | 302 µs | 435 µs | 434 µs |
| Probe-only run (no decoding, 1,056 callbacks) | 2.6 µs | 3.5 µs | 11 µs | 37 µs | 49 µs |

`ToUnicodeEx` is bimodal: ~4–6 µs normally, ~90–150 µs in about 10% of calls (a kernel lock shared with the foreground thread's own key processing, most likely; it did not depend on the flag). Typical is inside the 50 µs target; the 1 ms ceiling was never approached. `SendInput` → our callback latency for a probe key: p50 24–39 µs, max 854 µs.

---

## 5. Hook-loss detection (complete) and what it changes

- A **probe** = `SendInput` of a key-up of the unassigned VK `0xE8` with our `dwExtraInfo` marker. Seen by the hook 20/20, p50 24 µs after the call, types nothing into the EDIT (key-down + key-up also types nothing).
- `UnhookWindowsHookEx` (1.4–1.9 ms) → the probe is **not** seen within 150 ms → a missing probe detects a removed hook. Re-install (`SetWindowsHookEx`, 1.8–2.3 ms) → probe seen again. Clean.
- **Windows did not remove the hook after 12 consecutive callbacks that slept 1,100 ms each** (`LowLevelHooksTimeout` not set in `HKCU\Control Panel\Desktop`; each sleep was triggered by a marked probe key so only that key was delayed). After the strikes: `UnhookWindowsHookEx` ok, `SetWindowsHookEx` ok, probe seen. The "about ten strikes and you are gone" rule from the Windows 7 blog did **not** reproduce on 22H2 in this form. Keep the probe (it costs nothing and does detect a removal from any cause) and keep the callback fast anyway: a slow callback still stalls every keystroke on the system for its duration.

### What this changes in SPEC.md (do not edit SPEC.md from this note; decisions for the author)

1. **§2.1 / §4.2 hold budget.** "Real keys held ≤ 5 ms" → "held for the duration of one `SendInput`, measured ≈ 0.3–0.45 ms × events on this PC: 6 ms for a 3-letter word, ~13 ms for 8 letters; abort stays at 40 ms". Options to cut events: send Backspace as n downs + 1 up (apps treat repeated downs as auto-repeat), or select the word with Ctrl+Shift+Left (6 events) and type over it; both untested. The per-event cost is other LL hooks: the user can measure the share of WowHelper by quitting it and rerunning `keys.exe probe`.
2. **§2.5 of the note / §4 of the spec: `SendInput` atomicity.** Not atomic against other injected input (measured, §3.1). Hold-and-replay is mandatory and must span the whole call; no early release.
3. **§4.3 dead keys.** Keep flag `0x4` (127/127). But: the composer must accept the kernel-composed result (the hook sees the app's pending dead key), and the composition table must come from the layout (learned with `ToUnicodeEx` flag 0 on a worker thread), not from NFC: `'`+c = ç on US-International. Dead + dead = both chars, no chaining.
4. **§4.2 hook budget.** p50 2–12 µs, p99 ~190 µs, max 548 µs. Fine. Add "`ToUnicodeEx` occasionally takes ~100 µs".
5. **§4.2 "Windows silently removes hooks that are slow ~10 times"**: not observed on 22H2 (12 × 1.1 s). Keep the probe as the runtime check; drop the strike count from the spec text.
6. **Injection into other processes.** `SendInput` with `KEYEVENTF_UNICODE` into a Win32 EDIT: 100%. Scan-code typing via `VkKeyScanEx` + learned dead keys: works (manual self-test, `S:éàç«€ ok`; `œ` is not on the layout). WoW, Discord, Chrome etc.: still to be tested by hand (§6.3).
7. **Operational.** Any automated injection test must check the foreground before every `SendInput`; WoW in front stopped five runs here, correctly. Also: the engine's own `SendInput` must check it too (added).

---

## 6. How to run (when not gaming)

Build (once): `cd H:\MKOProjects\WinAutocorrect\spikes\keys && cargo build --release --offline` (falls back to `cargo build --release` if the cache lacks something). Binary: `target\release\keys.exe`. **Close WoW first** (or at least do not click into it): every run creates a small top-most window titled "test target (do not type here)", brings it to the front, types into it for 10–60 s, and stops itself the moment another window is in front. Runs are resumable; rerun the same command to continue. `--fresh` discards saved state.

### 6.1 Pending automated runs

| Command | Duration | Answers |
|---|---|---|
| `keys.exe matrix --separate` | ~40 s | the 127-case matrix against an EDIT hosted in a **second process** (`keys.exe target`): is the kernel dead-key state shared across processes (expected yes), and does flag 0 in our process break another process's dead keys |
| `keys.exe matrix --layouts 0000040C,00011009` | ~2 min | the matrix on French AZERTY and Canadian Multilingual Standard (both already installed, so nothing is loaded or unloaded; the test window's thread is the only one whose layout changes; the run prints the layout list before/after). Also prints each layout's dead keys and the NFC-rule differences |
| `keys.exe correct --early` | ~30 s | finishes the 200 early-release trials (132 done: 125 pass, 7 burst failures). Optional; the conclusion is already clear |
| `keys.exe probe` after quitting WowHelper | ~40 s | how much of the 300 µs/event `SendInput` cost is WowHelper's hook |
| `keys.exe auto` | ~2.5 min | the whole reference run again (matrix, 200 corrections, 50 undos, probe, SendInput cost) |

Already complete (no need to rerun): `keys.exe auto --fresh` → `results/run-all.md`; `keys.exe probe` → `results/run-probe.md`.

### 6.2 Manual mode: `keys.exe manual`

Open a console (PowerShell) in `spikes\keys`, run `.\target\release\keys.exe manual`. It installs the hook (quiet engine: the only correction it knows is "teh" → "the") and registers **Ctrl+Shift+Alt+K**. Then, for each app (WoW chat, Discord, Chrome, Edge, Notepad):

1. Click into the app's text field.
2. Press Ctrl+Shift+Alt+K and release all keys. It waits until the modifiers are up, then types one labelled line **with no Enter**: `U:éàçœ«€ ok` via `KEYEVENTF_UNICODE`.
3. Press it again → `S:éàç«€ ok` via scan codes + dead keys of the *active* layout (`œ` is skipped on US-International and the console says so).
4. Again → `P:éàçœ«€ ok` via clipboard + Ctrl+V (the clipboard text is saved and restored).
5. Again → it types `teh␠` as scan codes, the engine swallows the space and corrects to `the␠`. Press **Backspace** right after: `teh␠` must come back. You can also type `teh␠` yourself anywhere while it runs.
6. Compare what the field shows with the console, which prints for each press the foreground process name, the layout, what was sent and the hook timing so far. It never prints what you type.
7. Ctrl+C in the console quits (removes the hook).

Self-test of the same code against our own window: `keys.exe manual --selftest` (fires the real hotkey 4 times; done so far: U and S pass, P and correction not yet run because WoW took the front).

---

### 6.3 Runs of 2026-12-04 (night, WoW closed)

| Run | Result | File |
|---|---|---|
| `matrix --separate` (target EDIT in a second process) | flag 0x4: app text intact **127/127**, decoded matches 125/127. Flag 0: 17/127. The kernel dead-key state is shared across processes, as expected | `results/run-matrix-separate.md` |
| `matrix --layouts 0000040C,00011009` | US-International 127/127 again. French AZERTY: **91/91**. Canadian Multilingual: app text intact 93/93, decoded 92/93. Flag 0 breaks nearly everything on both (5/91, 6/93). Layout list unchanged | `results/run-matrix.md` |
| `manual --selftest` | all four pass: Unicode `U:éàçœ«€ ok`, scan codes `S:éàç«€ ok` (œ not typeable on US-Intl), paste `P:éàçœ«€ ok` with the clipboard restored, live `teh ` → `the ` | console |

The decoder misses, all harmless to the app's text:
- `~` + a non-composing consonant (`~t`, `~s`) in the separate-process run: the decoder emitted `~t` one key late. The M2 composer resolves (dead, non-composing base) at once.
- Canadian Multilingual AltGr+Z: `ToUnicodeEx` says `«`, but the app receives nothing (hook off too). The word model would see a `«` that isn't in the field.

Rule kept for M2: whenever the word model may be out of sync with the field, make no correction. In Tier 1 fields the UIA check before a correction catches both cases.

Operational: the Claude desktop app took the foreground every few seconds while messages arrived, which stopped runs (the foreground check working as designed). Minimising its window during a run fixed it. A run with Caps Lock on records inverted case in the "hook off" reference column, so start from `--fresh` with Caps Lock off.

## 7. Failures and oddities seen

- First composer (NFC rule + "second dead key becomes pending" + composing on top of the kernel's result): 17/132 (`results/run-matrix.md`). Fixed as in §2.1.
- Flag 0 run: besides doubling dead keys, 9 consecutive cases typed nothing at all into the EDIT (`~`+U … `~`+Shift+E), then recovered. Flag 0 can wedge the target's input, not just garble it.
- Early release: 7/26 burst failures `thec␠at␠` (§3.1, full timelines in `results/state/correct-early-failures.md`).
- Five runs stopped because `Wow.exe` ("waApplication Window") took the foreground; one because the foreground was NULL for an instant during activation (now tolerated for 300 ms). No test keystroke reached WoW: every `SendInput` was preceded by the check, and the engine's own injection checks too.
- `GetForegroundWindow()` can be NULL for a moment right after `SetForegroundWindow`; `bring_to_front` now re-checks stability over 400 ms.
- The user's layout list and foreground layout were identical before and after every run (`0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009`; foreground `0xf0010409`).
