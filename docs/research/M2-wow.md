# Making WinAutocorrect work in WoW chat

2026-12-04. Why WoW is hard, the options, and the design chosen. Builds on M0-keys, M0-context and what WowHelper already does with the game.

## The problem

Outside WoW, the app knows it is in a text field from UI Automation, and it can check the field's text before it corrects. WoW gives neither:

- **UIA:** WoW exposes nothing, and every query stalls the game for 50–270 ms (M0-context). Never query it.
- **No caret, no text:** the game draws its own edit boxes. Windows sees one window taking keys.
- **The same keys move your character.** With chat closed, `w a s d` and Space are movement and abilities, not text. Correcting then would be harmful, and even our ~10 ms hold of a key would be felt.
- **You play with a gamepad** (GamepadCompanion, Halo). Chat can open from a pad button or a click, so guessing "chat is open" from Enter and `/` presses is not reliable.

## What is already proven on this PC

- **Text into WoW chat from outside works:** WowHelper's voice feature pastes into the chat box (clipboard + Ctrl+V) every day.
- **An addon can tell an app its state through pixels:** GamepadCompanion draws a 1-px line of coloured cells at the game's bottom-left corner. WowHelper reads it with a GDI `BitBlt` of the corner (windowed or borderless; exclusive full screen reads black) or with DXGI desktop duplication.
- **Addons can rewrite the chat box:** AutocorrectForever (Aurelius Drake, GPL-2.0, English + German, active on your account) hooks the chat box's `OnTextChanged` and calls `SetText`. Forever does not block this.
- **Not yet proven:** that WoW accepts `KEYEVENTF_UNICODE` text and injected Backspace in its chat box (M0's pending hands-on test). `VK_PACKET` turns into `WM_CHAR` through `TranslateMessage`, which a chat box must handle, so it is very likely. If it ever fails, the fallback is the paste path, which is proven.

## Options

| Option | How | Verdict |
|---|---|---|
| A. Guess from keys | Enter, `/`, `R` open chat; Enter, Esc close it | No. Breaks with the gamepad, clicks and rebinds. A wrong guess sends keys into movement |
| B. Correction inside the game (a Lua addon) | Like AutocorrectForever: the addon edits the box itself | Not for our engine. It needs 88 MB of data and sub-ms Rust code; Lua would need its own, much weaker dictionary. EN+FR blending, accents and learning would be lost |
| **C. A link addon + the app's normal path** | A tiny addon says, in a few pixels, "a chat box has focus", plus a check of its text. The app corrects with its usual `SendInput`, only while the link says so | **Chosen.** Same engine, same learning, same undo. Fail-safe: no link, no correction |
| D. Ask WowHelper to relay GamepadCompanion's state | WowHelper already reads the strip | Later, maybe. It ties the two apps together, and GPC's strip has no chat cell today |

## Design (option C)

**The exact protocol is [WOW-LINK.md](../WOW-LINK.md)** (11 cells, a 12-bit hash, length mod 64, a 50 ms poll). Where the numbers below differ, WOW-LINK.md wins. The addon lives in this repo (`addons/WinAutocorrectLink/`) and is installed by copying, not in a git repo of its own.

### The addon: `WinAutocorrectLink` (new, in `_forever_\Interface\AddOns\`)

- Draws an 8-cell code, each cell 2×2 physical pixels, at the game's **top-left** corner (GPC owns bottom-left). Cells only change colour when the state changes; no per-frame work beyond one cheap check.
- What it encodes (one frame behind at most):
  - a fixed header (two sync colours, so the app knows the link is there and which way round it is);
  - **focus:** none / chat box / plain text box (mail body, notes) / code box (macro editor, search boxes: never corrected);
  - **text length** of the focused box (mod 256) and a **cursor-at-end** flag;
  - an 8-bit hash of the box's last word;
  - flags: AutocorrectForever loaded (so the app can warn about double correction), chat line is a `/command`.
- How it knows: `GetCurrentKeyBoardFocus()` on a 20 ms throttle plus the boxes' `OnEditFocusGained/Lost` and `OnTextChanged` hooks (`HookScript`, read-only: it never changes text, so nothing taints).
- Size: ~150 lines of Lua, tested with `lua5.1` like your other addons. Never draws in combat-protected frames; parented to `UIParent` at the highest strata, mouse disabled.

### The app

- WoW gets a new per-app mode, **Correct via link**. While WoW is in front and this mode is on, the hook stays installed (2–3 µs per key, M0). With the mode off (the default until you've tested it), the hook is removed while WoW is in front, as now.
- At each letter typed in WoW, the context thread reads the code with one GDI `BitBlt` of a 16×2 box (WowHelper's `screen.rs` method, ~1 ms, never on the hook thread).
- A word is corrected only if the latest code says: chat or plain box focused, cursor at the end, the box's length matches the app's word model, and the last-word hash matches. Any mismatch or a missing link → no correction. That's WoW's equivalent of the Tier 1 UIA check.
- The correction is the usual one: Backspaces + Unicode text + the boundary key replayed. Paste is the fallback if WoW refuses Unicode input.
- `/commands`, item links (`|H…|h`), and names: the link flags commands, the shape gates already skip `[links]`, and the WoW name import (ForeverNames' saved data is the best source) protects names.
- If AutocorrectForever is loaded, the settings page and the tray say so once: "Autocorrect Forever also corrects WoW chat. Turn one off to avoid double fixes." Ours adds French, accents and learning. Its English fixes overlap.

### What you check in the game (5 minutes, when you next play)

1. Enable the WinAutocorrectLink addon, `/reload`.
2. In WinAutocorrect, Apps → World of Warcraft → "Correct via link".
3. Open chat, type `teh ` → `the `, then Backspace right away → `teh ` returns. Type `c'est ca ` → `c'est ça `.
4. With chat closed, walk around and use abilities: nothing must change.
5. Open the macro editor and type: nothing must be corrected.

## Build order

After the core and the settings window: the addon (with lua5.1 tests, committed in its own local git repo like your other addons, not pushed until you say so), then `wowlink.rs` (pure decoder, tested on synthetic pixels) and the capture in `sys/`, then the per-app mode.
