# WinAutocorrect Link

A WoW Forever addon that tells the WinAutocorrect app, through 11 coloured cells of 2 × 2 pixels at the top-left corner of the screen, whether a text box has the keyboard and a check of its text. The app corrects your typing in WoW chat only while it reads that code. The protocol: [docs/WOW-LINK.md](../../docs/WOW-LINK.md); why: [docs/research/M2-wow.md](../../docs/research/M2-wow.md).

Read-only: it never changes a box's text and calls nothing protected. No saved settings.

## Install

Copy this folder to `_forever_\Interface\AddOns\WinAutocorrectLink\` (so `AddOns\WinAutocorrectLink\WinAutocorrectLink.toc`). Then in WinAutocorrect: Apps › World of Warcraft › Correct via link.

## Commands

| Command | Does |
|---|---|
| `/wal` | Prints the state: focus kind, characters, token hash, cursor at the end, Autocorrect Forever, the code |
| `/wal test` | Shows or hides a big copy of the strip under the top of the screen (off by default) |

## What it encodes

- Focus: none, chat (`ChatFrameNEditBox`, a box with `.chatFrame`, the active chat window), plain text (mail body, guild, officer and friend notes, letters, other multiline boxes), or code or search (macro editor, search and filter boxes, numeric boxes, name and amount popups; also whatever it is unsure of). Code boxes are never corrected.
- The cursor at the end of the text; a chat line starting with `/`; Autocorrect Forever loaded and enabled.
- The text's length in characters mod 64, and the low 12 bits of FNV-1a 32 over the last token. With no box these are those of empty text.

It recomputes on the hooked boxes' focus, text and cursor events, plus a 50 ms check of `GetCurrentKeyBoardFocus()` for boxes it has not seen, and repaints only the cells that changed.

## Files

- `Encoder.lua`: bits, cells, FNV-1a, token, parity, UTF-8 length. Pure Lua, no WoW API.
- `WinAutocorrectLink.lua`: the strip, hooks, classification, commands.
- `tests/encoder.lua`, `tests/addon.lua`: run from this folder with `lua5.1 tests/encoder.lua` and `lua5.1 tests/addon.lua`. `tests/encoder.lua --write` regenerates `tests/vectors.txt` (text → payload → cells), which the app's decoder tests reuse.
