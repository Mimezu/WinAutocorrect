# M2 live tests (2026-12-04, night)

The core app (step 1) run for real on this PC while the user slept, with WoW closed. A test copy ran from a scratch folder with its own data folder (`WINAUTOCORRECT_DATA`), so nothing reached the user's profile. A driver typed like a keyboard: scan codes, the layout's real dead keys, ~55 ms between keys, no marker. It typed only into windows it had started (Notepad, a throwaway Edge profile, a fake game) and read the text back.

## Results

| Test | Result |
|---|---|
| Notepad, 12 sentences (typos, `i` → `I`, sentence capitals, `l'ecole` → `l'école`, `tres` → `Très`, `naïve` by dead keys, names, acronyms, Backspace undo) | **11/12**, three runs in a row. The miss: `c'est ca` alone stays `ca` (P(fr) 0.65 < 0.8: the spec's caution, not a bug) |
| Edge textarea (Chromium, UIA Tier 1), same 12 | **11/12**, same miss |
| Fast bursts, 0–8 ms between keys | 3/3 sentences right. Corrections took 1.8–7.4 ms of held keys |
| Learning across sessions | Session 1: one Backspace undo holds for the session. Session 2: corrected again, second undo makes it permanent. Session 3: left alone after a restart (learned.dat, DPAPI) |
| On/off shortcut Ctrl+Shift+Alt+K | Off: the typo stays. On again: corrected |
| Password box (Edge) | Field `Password`, nothing changed |
| A game in front (`Wow.exe`, a stand-in window) | `hook removed` as it came to the front, `hook installed` when it left |
| Idle | 0 ms CPU in 30 s; 13.7 MB working set (3.1 MB private); 10 threads |
| Hook time | avg 17 µs, max 518 µs over a session (budget: < 50 µs avg, 1 ms ceiling) |

## Bugs found and fixed

1. **Focus changes were never seen.** `SetTimer(NULL, id, …)` ignores the ID asked for and returns its own; the loop waited for ID 1 forever. Every correction then checked the text of whatever field was focused at start-up, failed, and was skipped (safe, but nothing worked). Fixed: the live timer IDs are kept (`sys/context.rs`).
2. **A steady stream of focus events starved the snapshot.** Re-arming the coalescing timer on every event pushed it back indefinitely. Fixed: the snapshot fires 30 ms after a burst's first event.
3. **Missed focus events, defence in depth.** The hook now passes the foreground window with each key. If it is not the window the context describes, the engine asks for a fresh snapshot and arms nothing until it matches. Seen working in the Edge run ("context is for another window: refresh asked", then normal corrections).
4. **The UIA check failed once a field held more than ~200 characters.** The range was moved back 200 characters (a line break is one) but read with `GetText(200)` (a line break is two UTF-16 units), which cut off the range's end: the word being checked. Fixed: read the whole range, keep its tail.
5. **The toggle shortcut was never registered.** The engine thread asked for it before the hotkey thread existed. Fixed: the hotkey thread starts first, and an early request is kept and applied.
6. **Every built-in Windows program was one "app".** Notepad, cmd, mstsc… share the product name "Microsoft® Windows® Operating System", so "Off in this app" in Notepad would have turned off all of them. Fixed: generic product names count as none and the exe decides (`apps::specific_product`).
7. **File Explorer was corrected** (rename boxes, address bar, search: names and paths). Now off by default, with Windows Search and the Start menu.
8. **Engine: an elision at a sentence start had no capital** (`c'est` stayed lowercase). Fixed: `C'est`, `L'école`.
9. **Engine: after `c'est`, the previous word for the bigram was the unknown `c'est`.** Now its second part (`est`), for French elisions only (`don't`, `it's` unchanged). M1 eval re-run both ways: all targets still MET, recall 74.7 %.

## The WoW link, end to end (a stand-in game)

A small `Wow.exe` (a text box) painted the link strip itself from its box, following WOW-LINK.md, with "Correct via link" on:

| Stand-in state | Typed | Result |
|---|---|---|
| Strip: chat box | `i will recieve the pacakge` | `I will receive the package` |
| No strip | same | left alone ("no WoW link") |
| Strip: code box | same | left alone |
| Strip frozen (stale) | same | left alone (hash mismatch) |
| `/w Bob …` | `recieve` | left alone (command) |
| Strip: chat box, French | `a l'ecole` | `a l'école` |

Each strip read took 1.4–10.7 ms (GDI). Without UIA the app doesn't know what was in the box before it started typing, so a 3-letter typo right at the start (`teh`) is left alone unless the previous word backs the fix (the engine's rule after an unknown context); longer typos are fixed.

## Not tested tonight

- Discord, Word, real Chrome: they hold the user's own content; a throwaway Edge profile stood in for Chromium.
- Real WoW chat and the addon in the game (needs the user's account; steps in WOW-LINK.md and APP.md §11).
- The tray icon and menu by eye, balloons, start with Windows: need a look at the screen.
- Keys held during a correction: the driver can't overlap a correction (it waits for each key). M0 proved it (200/200) and the replay test covers the order.
