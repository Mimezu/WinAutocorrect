# M0 results

2026-12-03. Three spikes, each with its own crate in `spikes/` and its own detailed note. SPEC.md is updated with everything below.

| Spike | Note | Code |
|---|---|---|
| Keys: hook, dead keys, injection, hold-and-replay | [M0-keys](M0-keys.md) | `spikes/keys` |
| Context: UI Automation, caret, ghost overlay | [M0-context](M0-context.md) | `spikes/context` |
| Model speed: Qwen3-0.6B via llama.cpp | [M0-bench](M0-bench.md) | `spikes/bench` |

## What's now known

| Question | Answer |
|---|---|
| Can the hook decode US-International dead keys without breaking them? | Yes: 127/127 with `ToUnicodeEx` flag 0x4 (flag 0 breaks 110/127). Learn each layout's compose table at startup; Unicode NFC rules are wrong for 17/80 pairs |
| Is a correction glitch-free while you keep typing fast? | Yes: 200/200, incl. 5 ms bursts, if real keys are held for the whole `SendInput` call |
| How long is a key delayed by a correction? | p50 6.3 ms, p99 10.5 ms (each injected event costs ~0.3 ms). Under one frame at 60 Hz, below perception |
| Hook speed | p50 2.3 µs, p99 ~190 µs. A probe key detects a removed hook |
| Backspace undo | 50/50 |
| Which apps expose text and caret? | Chrome, Edge, Discord, XAML (Settings, Search): yes, 0.2–3.6 ms warm. Battle.net (CEF): yes, slower. WoW: nothing, and every query stalls 50–270 ms (so never query it). Enpass: correctly classed as a password manager |
| Traps found | `GetVisibleRanges` takes ~1 s in Discord (read one range instead, ~10 ms). Chromium needs the ARIA role to tell a message box from the page. Battle.net runs from a renamed exe |
| Ghost overlay | Draws, click-through, never takes focus. Not yet checked at a real caret |
| Model speed (CPU / 7900 XT) | 4-word suggestion 113 / 20 ms. Per-keystroke update 16 / 3 ms. Cold 300 tokens 0.49 s / 0.017 s. Draft + one-pass check 21 ms on the CPU. RAM 0.8–0.9 GB |
| Can the Rust app use the model today? | Not yet: `llama-cpp-2` needs libclang to build (VS component "C++ Clang Compiler", or the next crate release) |

## Still to do: hands-on, when you're not gaming

These need your desktop and a few minutes each. Close WoW first, or at least don't play while running the keys tests: they take focus.

1. **Keys, automated** (opens its own window and types into it; don't touch the keyboard while it runs):
   ```
   cd H:\MKOProjects\WinAutocorrect\spikes\keys
   .\target\release\keys.exe matrix --separate
   .\target\release\keys.exe matrix --layouts 0000040C,00011009
   ```
2. **Keys, manual:** run `.\target\release\keys.exe manual`, then click a text field and press **Ctrl+Shift+Alt+K** four times. Each press types one method in turn:
   1. Unicode
   2. Scan codes
   3. Paste
   4. a `teh ` → `the ` correction. Press Backspace right after it: `teh ` must come back.

   Compare the field with the console. Do this in **WoW chat** (the key unknown), Discord, Chrome, Edge and Notepad. Ctrl+C quits. Details: M0-keys §6.
3. **Context watch:** run `H:\MKOProjects\WinAutocorrect\spikes\context\target\release\context.exe watch`, then click and type in Chrome (page box + address bar), Edge, Discord, Notepad, Word, WoW chat, an Enpass password field, and the Settings search. Check that the faint "ghost words here" sits right after the caret at the text's size, and that no ghost appears in WoW or Enpass. The table of what to expect is in M0-context §5.

Report what you see (especially WoW chat and where the ghost lands), and M0 is closed.

## Next: M1

M1 is the correction engine as a pure Rust crate, plus the data pipeline and the evaluation harness. It runs entirely in the background: nothing on screen and no keyboard. It needs downloads of the dictionary and frequency data (SCOWL, Grammalecte fr_FR, wordfreq, Lexique 3.83, Leipzig EN/FR samples).
