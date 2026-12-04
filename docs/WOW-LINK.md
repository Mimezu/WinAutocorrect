# The WoW link: protocol

How the `WinAutocorrectLink` addon tells the app what the game's keyboard focus is, in a few pixels. Why this design: [research/M2-wow.md](research/M2-wow.md).

Rule: **no link, no correction.** The app corrects in WoW only while it reads a valid code that matches what it typed.

## Where

- An 11-cell strip at the **top-left corner of the game's client area**, one row. GamepadCompanion owns the bottom-left; the two never meet.
- Each cell is **2 × 2 physical pixels**, pixel-aligned (the addon converts physical pixels to UI units with the effective scale, as GamepadCompanion's strip does). Cell `k` covers x = 2k…2k+1, y = 0…1.
- Drawn on a frame parented to `UIParent` at `TOOLTIP` strata, mouse disabled, never hidden by the addon while the player is in the world. `UIParent` hidden (Alt+Z) hides it too: the app then sees no link and doesn't correct.

## Colours

Every cell is one of 8 pure colours: each channel 0 or 255. The app thresholds each channel at 128.

| Bit in a cell | Channel |
|---|---|
| bit 0 | R |
| bit 1 | G |
| bit 2 | B |

## Cells

| Cell | Content |
|---|---|
| 0 | header: magenta (R+B = 5) |
| 1 | header: cyan (G+B = 6) |
| 2 | header: yellow (R+G = 3) |
| 3–10 | payload bits 0–23, three per cell: cell 3 holds bits 0–2, cell 4 bits 3–5, … cell 10 bits 21–23 |

## Payload (24 bits)

| Bits | Field |
|---|---|
| 0–1 | focus: 0 = no edit box, 1 = chat box, 2 = plain text box (mail body, notes, guild/officer notes, a letter), 3 = code or search box (macro editor, search fields, numeric boxes): never corrected |
| 2 | cursor is at the end of the text (`GetCursorPosition()` is a byte offset: at the end = offset ≥ the text's byte length; a box without it counts as at the end) |
| 3 | the chat line starts with `/` (a command); set for focus 1 only |
| 4 | Autocorrect Forever is loaded and enabled |
| 5–10 | length of the box's text in characters (UTF-8 code points), mod 64 |
| 11–22 | low 12 bits of FNV-1a 32 over the UTF-8 bytes of the **last token**: the longest suffix of the text that holds no space, tab or newline (empty text: the hash of zero bytes) |
| 23 | even parity over bits 0–22 |

FNV-1a 32: `h = 2166136261; for each byte b: h = (h XOR b) * 16777619 mod 2^32`.

With no edit box (focus 0), length and hash are those of empty text: payload `EE2800` (`EE2810` with Autocorrect Forever on). Test vectors, shared by the addon's Lua tests and the app's Rust tests: `addons/WinAutocorrectLink/tests/vectors.txt`.

## When it changes

The addon recomputes on `OnEditFocusGained` / `OnEditFocusLost` / `OnTextChanged` / `OnCursorChanged` of the boxes it has hooked (read-only `HookScript`; it never changes text), plus a cheap check of `GetCurrentKeyBoardFocus()` at most every 50 ms for boxes it hasn't seen yet, and a secure hook on chat activation (`ChatFrameUtil.ActivateChat`, else `ChatEdit_ActivateChat`) so whisper boxes are hooked before the first poll. During `OnEditFocusLost` the API still returns the losing box; the addon treats it as no box. It repaints only the cells whose colour changed. The code shown on screen lags the game's state by one rendered frame.

## How the app uses it

1. WoW in front and the app's WoW mode is "Correct via link": the hook stays in (see `docs/APP.md`).
2. When the engine arms a correction in WoW, the context thread waits ~35 ms (one or two frames), grabs the 22 × 2 px strip with one GDI `BitBlt` (WowHelper `screen.rs`), and decodes it.
3. The correction goes ahead only if: header right, parity right, focus is 1 or 2, cursor at the end, not a command line, and the token hash equals the hash of the app's own last token. If the app knows the field's length, it must match too.
4. Anything else (no header, stale code, exclusive full screen reading black) → no correction, counted in the stats.
