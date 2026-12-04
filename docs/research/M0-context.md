# M0 · Context spike: UI Automation, the caret ladder and the ghost overlay

2026-12-03. Windows 10 Home 22H2, Ryzen 7 9800X3D, rustc 1.99, `windows` 0.62.2 (offline cache).
Measures what [01 §3, §5, §8](01-windows-input.md) estimated and what [SPEC §4.1, §4.2, §7](../SPEC.md) assumes.
Everything here was measured **passively**: no focus change, no key, no click. Only counts, lengths,
rectangles and timings were recorded; no text content was printed or saved.

## 1. What was built

`spikes/context/` — a standalone crate (edition 2024, `windows` 0.62.2 only, builds with `cargo build --release --offline`).

| File | What |
|---|---|
| `src/uia.rs` | COM MTA, `CUIAutomation8` → `IUIAutomation2` with connection/transaction timeouts (1 s watch, 3 s survey). One **cache request** (14 properties + TextPattern, TextPattern2, ValuePattern) so classification is one cross-process call. Tier classifier (SPEC §4.1 + the ARIA fix below). Text before the caret (`GetCaretRange` or the selection's end, moved back 200 chars, **length only**), visible words (`GetVisibleRanges` per-range, the same ranges merged into one `GetText`, and `DocumentRange.GetText(20k)` as a reference; counts + a `HashSet<u64>` of FNV-1a word hashes, timed), UIA caret rect (degenerate range, else the previous character's right edge), `FontName`/`FontSize` attributes. |
| `src/caret.rs` | Rungs 2–3 of the caret ladder: `AccessibleObjectFromWindow(OBJID_CARET)` + `accLocation`, `GetGUIThreadInfo().rcCaret` + `ClientToScreen`. |
| `src/events.rs` | `SetWinEventHook` out-of-context (no DLL) for `EVENT_SYSTEM_FOREGROUND`, `EVENT_OBJECT_FOCUS`, `EVENT_OBJECT_LOCATIONCHANGE` filtered on `OBJID_CARET`. |
| `src/overlay.rs` | The ghost: `WS_POPUP` + `WS_EX_LAYERED\|TRANSPARENT\|NOACTIVATE\|TOOLWINDOW\|TOPMOST`, premultiplied 32-bit DIB, GDI text read as coverage, composed at 50 % alpha, `UpdateLayeredWindow`; own thread with a message pump; `WM_NCHITTEST → HTTRANSPARENT`, `WM_MOUSEACTIVATE → MA_NOACTIVATE`. Font = UIA size in points × dpi/72 when exposed, else caret height / 1.3. |
| `src/words.rs` | Word split (letters/digits, inner `'`/`-`), case fold, FNV-1a 64 → `HashSet<u64>`; unit-tested. |
| `src/sys.rs` | Process names, top-level window enumeration (incl. minimised / cloaked with `--all`), per-monitor DPI awareness v2, timing. |
| `results/*.txt` | The raw outputs of the runs below (counts and timings only). |

### How to run

```
cd H:\MKOProjects\WinAutocorrect\spikes\context
cargo build --release --offline            # falls back: drop --offline
.\target\release\context.exe survey        # passive: focused element ×N, then every top-level window
.\target\release\context.exe survey --all --samples 2   # also hidden/cloaked windows (Settings)
.\target\release\context.exe watch [--seconds N] [--no-overlay]   # one line per focus/caret change + ghost
.\target\release\context.exe overlay-test [--at X,Y] [--seconds N]  # the ghost alone, with self-checks
```

## 2. Results per app

Runs: `survey-1-cold` (first UIA contact with every app this session), `survey-2-warm`, `survey-3-all-windows`,
`survey-4-aria`, `watch-10s`. "cold" = the first call our process ever made to that app; "warm" = the best of
3 immediate repeats. All times in ms.

### 2.1 Classification and text exposure (focused element or the first Edit/Document found)

| App (exe) | Framework | Element found | Patterns | ARIA | Tier (rule) | Text reach |
|---|---|---|---|---|---|---|
| Chrome (`chrome.exe`) | Chrome (native UIA) | omnibox: Edit, class `OmniboxViewViews` | Text + Value (**no Text2**) | textbox | 1 | caret rect yes; 0 words (empty). Page fields: hands-on |
| Edge (`msedge.exe`) | Chrome | omnibox: Edit | Text + Value (no Text2) | textbox | 1 | same as Chrome |
| Discord (`Discord.exe`, Electron) | Chrome | idle focus = page **Document**, ValuePattern `IsReadOnly=true` | Text + Value (**no Text2**) | document / **readonly** | 0 (aria readonly) | 200 chars before the selection end; caret rect `uia-caret` (614,1330 1×27); `OBJID_CARET` answers; font `gg sans / 12.0 pt`. Composer: hands-on |
| World of Warcraft (`Wow.exe`) | Win32 (`waApplication Window`) | the Window only | none | – | 3 (exe) | **nothing**: no element, no caret of any kind |
| Battle.net (on disk `temp_…(1).exe`, Qt 5.15 + CEF) | Qt root, Chrome inside | Document (CEF), `IsReadOnly=true` | Text + **Text2** + Value | – | 0 | `GetVisibleRanges` → **E_NOTIMPL**; `DocumentRange.GetText(20k)` works; caret2 `isActive=false`; `uia-prevchar` rect |
| Enpass (`Enpass.exe`, Qt 6.8) | Qt | search box: Edit, `SearchBox_QMLTYPE` | Text + Text2 + Value | – | 0 (password manager) | text reads skipped by policy; `IsPassword=no` on the search box; **system caret present** (`gui-caret` yes) |
| Settings (`SystemSettings.exe`, suspended/cloaked) | XAML CoreWindow | none while suspended | – | – | 0 | nothing (app suspended). Live XAML reference below |
| Windows Search (`SearchApp.exe`, XAML) — caught by `watch` | XAML | Edit | Text + Text2 + Value | – | **1** | caret2 active, `uia-caret` 1×25, font `Segoe UI / 11.2 pt` |
| Explorer (`explorer.exe`) | DirectUI | `SearchEditBox` Edit | Text + Value | – | 1 | caret rect yes |
| Claude desktop (`claude.exe`, Electron) | Chrome | page Document | Text + Value | document / readonly | 0 | first contact: **no element at all**; next run: found |
| Overwolf (WinForms hosting CEF) | WinForm root, Chrome inside | Document | Text + Value | document / readonly | 0 | 175 words / 77 ranges |
| BridgeControl (WPF) | WPF | none | – | – | 0 | no Edit/Document in the visible tree |
| conhost (consoles) | – | Document | Text | – | – | 30 visible ranges, 1.4 ms |

### 2.2 Latency per app

| App | `ElementFromHandle` cold / warm | `FindFirst` Edit\|Document (Descendants) cold / warm | `GetFocusedElement` (cached) cold / warm | Visible text |
|---|---|---|---|---|
| Chrome | 21.0 / 0.7 | 31.9 / 8.9 | – | 0.3 (empty omnibox) |
| Edge | 45.3 / 0.9 | 13.3 / 8.1 | – | 0.3 |
| Discord | 2.0 / 0.7 (a11y already on) | 25.5 / 11.0 | **50.9** / 0.8–1.9 | `GetVisibleRanges` alone **861–1013**, + per-range `GetText` 850–1067 (266–379 ranges, 761–1161 words); **merged one `GetText` 8.8–10.0** (≈2000 words); `DocumentRange.GetText(20k)` 7.9–9.0 (≈11.4–11.9 k chars) |
| WoW | **203–216 / 233** | **267 / 200–267** → nothing | **48–115** (foreground) | – |
| Battle.net | 44.0 / 1.7 (CEF window), 5.3 / 1.4 (Qt window) | 20.1 / 8.2 | – | `GetVisibleRanges` E_NOTIMPL; `DocumentRange.GetText(20k)` **68–79 cold**, 1.9 (Qt window) |
| Enpass | 47.6 / 1.3 | 22.3 / 19.1 | – | skipped |
| Settings (suspended) | 8.1 / 2.3 | 6.2 / 3.7 → nothing | – | – |
| SearchApp (XAML, live) | – | – | 11.1–13.6 / 1.4–2.2 | 0.3 (1 range) |
| Explorer | 1.3 / 0.8 | **59.1 / 56** (DirectUI walk) | – | 0.2 |
| Claude desktop | 5.5 / 0.7 | 20.7 / 11.2 | – | 0.1 |
| Overwolf | 27.2 / 2.2 | 48.2 / 12.6 | – | `GetVisibleRanges` 107–115; merged 3.0–3.4 |
| BridgeControl (WPF) | 48.9 / 1.2 | **163.9 / 69.5** → nothing | – | – |

Per-step costs once an app is warm (the focused-element path the context thread will run):

| Step | XAML (SearchApp) | Chromium (Discord document) |
|---|---|---|
| `GetFocusedElementBuildCache` (all properties + 3 patterns) | 1.4–2.2 | 0.8–1.9 |
| Caret range (`GetCaretRange` / selection) | 0.1 | 0.2–1.1 |
| 200 chars before the caret (`MoveEndpointByUnit` + `GetText`) | 0.2–0.4 | 1.9–3.6 |
| Caret rect (`GetBoundingRectangles`) | 0.2–0.3 | 0.1–0.6 |
| Font name + size (2 × `GetAttributeValue`) | 0.3 | 0.6–1.7 |
| `OBJID_CARET` via `accLocation` (3 HWNDs tried) | 0.1 | 0.4–0.8 (first call 5–23) |
| `GetGUIThreadInfo` | 0.00–0.03 | 0.00 |
| **Whole snapshot without visible text** | **3.2–4.5** | **≈6–8** |
| Word-set hash (split + fold + FNV-1a into `HashSet<u64>`) | 2–7 µs (0 words) | 124–186 µs for 1077–1161 words |

### 2.3 Caret rect ladder: which rung answered

| App | 1. UIA caret range rect | 2. `OBJID_CARET` | 3. `GUITHREADINFO.rcCaret` |
|---|---|---|---|
| Chromium (Chrome, Edge, Discord, Claude) | **yes** wherever TextPattern exists, even for a degenerate range (1 px wide) and even on an unfocused window | yes only for the focused Chromium window (Discord while focused, Claude once); first call 5–23 ms | no |
| XAML (SearchApp) | **yes** (caret2 `isActive=true`) | no | no |
| Qt + CEF (Battle.net) | via previous char (`uia-prevchar`) | no | no |
| Qt (Enpass) | skipped by policy | no | **yes** (Qt creates a system caret) |
| WoW | no | no | no |
| WPF, WinForms shells | – | no | no |

### 2.4 Overlay (`overlay-test`, verified programmatically)

- Window created with `exstyle=0x80800a8`: LAYERED, TRANSPARENT, NOACTIVATE, TOOLWINDOW, TOPMOST all present.
- Shown with `SW_SHOWNOACTIVATE` + `SWP_NOACTIVATE`: **focus HWND and foreground window unchanged** (WowHelper → WowHelper; later runs over a focused WoW).
- **Click-through:** `WindowFromPoint` at the ghost's centre returned `Wow.exe`'s window underneath, not the ghost.
- **Actually on screen:** 8/12 probed screen pixels along the text's midline changed when the ghost appeared (GDI screen read).
- Repositioned and re-fonted (Consolas, caret height 28 → 22 px font) with one `UpdateLayeredWindow`; hidden cleanly; the window is destroyed on quit.
- Draws `"ghost words here"` at 50 % alpha, mid-grey, left edge = caret right edge + 1 px, vertically centred on the caret. Sizes: caret 20 px → 15 px font (118×24 window); 28 px → 22 px (196×30).
- Not yet seen by a human at a real caret: that is the hands-on step.

### 2.5 Events (`watch`, 10 s, passive)

The out-of-context hooks delivered **440 callbacks in 10 s** of nobody typing (cursor/window location changes we drop in the callback). `EVENT_OBJECT_FOCUS`/`FOREGROUND` caught two real focus changes made by someone else (SearchApp → Discord) and produced one full snapshot each (13.6 ms cold XAML, 1.9 ms warm Discord). `OBJID_CARET` location-change events were not observed because nobody typed; hands-on.

`watch` ran three times for 6–20 s each and quit cleanly on its deadline; it never changed the foreground.

## 3. Surprises

1. **`GetVisibleRanges` is a trap on Chromium documents: 0.86–1.0 s** in Discord's chat document (the call itself, not the per-range `GetText`s), 107–115 ms in a CEF document. Merging first..last into one range and calling `GetText` once costs **9–10 ms** for ≈2000 words, and `DocumentRange.GetText(20000)` 8–9 ms. On single-line Edits it is 0.1–0.4 ms.
2. **WoW blocks every UIA call for 200–270 ms** (`ElementFromHandle` 203–233, `FindFirst` 267, `GetFocusedElement` 48–115 when it is foreground) and exposes nothing, not even a system caret. A context thread that touches WoW through UIA stalls for a quarter second per call.
3. **Chromium reports a multiline/contenteditable page as `Document` with `ValuePattern.IsReadOnly=true`**, and its idle focus is the page document. SPEC §4.1's "Edit/Document + TextPattern + not read-only" would put the page at Tier 0 correctly, but only because of ValuePattern; the composer will likely be a `Document` too (Chromium maps multiline text fields to Document). The **ARIA role** (`UIA_AriaRolePropertyId`: `textbox` vs `document`) and `AriaProperties` (`readonly=true`) are free in the same cache request and disambiguate. Added to the classifier.
4. **TextPattern2 is not universal**: Chrome and Edge omniboxes, Discord and Claude (Electron) expose TextPattern **without** TextPattern2, so `GetCaretRange` is unavailable there; the selection's end works as the caret and its degenerate range still returns a bounding rectangle. XAML and Qt/CEF do expose TextPattern2.
5. **Chromium's tree arrives asynchronously after first contact**: the Claude desktop window answered "no Edit/Document" to the first `FindFirst` (20 ms) and all three immediate retries, then had a Document on the next run. The 20–50 ms "cold" `ElementFromHandle` to Chromium/Qt/WPF/WinForms apps is the accessibility wake-up; afterwards 0.6–1.8 ms.
6. **Battle.net runs from a renamed exe** (`temp_<hash> (1).exe`, its self-update), so per-exe rules keyed on `Battle.net.exe` would miss it; and its CEF `GetVisibleRanges` returns E_NOTIMPL.
7. `GetGUIThreadInfo` found a system caret only in Enpass (Qt). Chromium and XAML have none; Notepad/Word (classic Win32/RichEdit) remain to be seen hands-on.
8. Font attributes are exposed by Chromium (`gg sans`, 12.0 pt) and XAML (`Segoe UI`, 11.2 pt): the overlay can match the host font there.
9. Explorer's DirectUI tree costs 53–59 ms per `FindFirst`, WPF (BridgeControl) 62–164 ms: descendant searches are not cheap outside Chromium either. The focused-element path (no search) is what matters, and it is 1–2 ms warm.

## 4. What this changes in SPEC.md (proposed; SPEC not edited)

1. **§4.1 Tier rule.** Keep "Edit/Document + TextPattern + not password + not read-only", and add: read `AriaRole`/`AriaProperties` in the same cache request; `aria readonly=true` → Tier 0; Chromium `Document` with ARIA `textbox` is editable even if `ValuePattern.IsReadOnly` says otherwise; Chromium `Document` with ARIA `document` is the page → Tier 0. Also treat a `Document` only as Tier 1 when `HasKeyboardFocus` is true.
2. **§4.1 / §9.1 Games.** Decide Tier 3 **by exe before any UIA call** and never call UIA (not even `GetFocusedElement`) while a game profile is foreground: WoW costs 50–270 ms per call. The foreground HWND's process name is enough. WoW has no caret of any kind → ghost text in WoW is a fixed strip or nothing, as written.
3. **§6.3 Window words / §4.2 Context refresh.** Do **not** use `GetVisibleRanges` on Document controls. Read the words from one range: the caret range expanded back/forward N characters (`MoveEndpointByUnit`) or `DocumentRange.GetText(cap)` (8–10 ms for ~12 k chars in Chromium). Budget the whole context read at ≤ 20 ms warm and run it on the context thread after a focus change and on idle, never per key. `GetVisibleRanges` stays only for single-line Edits (0.1–0.4 ms) or behind a per-app flag.
4. **§4.2 UIA check of the word (1–10 ms).** Confirmed: 200 chars before the caret cost 0.2–0.4 ms in XAML and 1.9–3.6 ms in Chromium when warm; the whole snapshot without visible text is 3–8 ms. Add a **warm-up** rule: on a foreground change to a new process, expect the first UIA call to take 10–50 ms (Chromium accessibility wake-up) and the Chromium tree to be empty for the first ~100 ms; re-query once after a short delay before declaring Tier 0.
5. **§7 Caret ladder.** The order holds, but with new facts: rung 1 (UIA range rect) answered in every app with TextPattern, including degenerate ranges; rung 2 (`OBJID_CARET`) answered only for the focused Chromium window; rung 3 (`GUITHREADINFO`) only for Qt so far. When TextPattern2 is missing (Chrome/Edge omnibox, Electron), use `GetSelection()[0]` collapsed to its end as the caret range. Font: use UIA `FontSize` (points) × dpi/72 when present, else caret height / 1.3.
6. **§9 Per-app rules.** Key them on something sturdier than the exe file name (Battle.net = `temp_… (1).exe` during updates): product name from the version resource, or exe name with a fallback to the top-level window class (`Qt5151QWindowIcon` + CEF child).
7. **§2 rule 5 / §11 Privacy.** The password-manager rule by process name works for Enpass (Qt, `Enpass.exe`) and the field-level `IsPassword` is readable in the same cached call; keep both. Settings (UWP) is suspended when not shown and exposes nothing; when live it is XAML like the Search box, a clean Tier 1.
8. **§4 Context thread.** Confirmed design: COM MTA + `SetWinEventHook` out-of-context (no DLL) + `IUIAutomation2` timeouts. The hook delivers ~44 callbacks/s at idle from cursor moves; filtering in the callback is enough. Coalesce focus bursts (30 ms) before the snapshot.

## 5. Hands-on steps (the user, when the keyboard is free)

```
cd H:\MKOProjects\WinAutocorrect\spikes\context
.\target\release\context.exe watch
```
It prints one line per focus/caret change and draws `ghost words here` at the caret. Nothing you type is printed.
Quit with Ctrl+C (or run with `--seconds 120`).

One line reads: `[time] focus Discord.exe tier1(editable + TextPattern) Document pw=no ro=no aria=textbox/multiline pats=Text+Value fw=Chrome focusable=yes before=57ch vis=312w/140u/3r(hash 41us) caret=uia-caret@(x,y w×h) [uia=… caret2=… msaa=… gui=…] font=gg sans/12.0 ms: focus=1.9 caret=0.4 before=2.1 rect=0.1 font=0.8 vis=3.2 msaa=0.5 gui=0.00 total=9.0 COLD`
— `tier`, control type, `pw` (IsPassword), `ro` (ValuePattern), `aria`, patterns, `before` = characters before the caret, `vis` = visible words / unique / ranges, the caret rectangle and which rung gave it, the font, and the time of each call. `COLD` marks the first read of that process.

Click into each field, type a few words, pause, type again, and check:

| Where | Expect in the console | Expect on screen |
|---|---|---|
| **Chrome**: a page text box (e.g. a search field), then the address bar | `tier1`, Edit or Document with `aria=textbox`, `pats=Text+Value`, `before=` growing as you type, `caret=uia-caret` | the ghost right of the caret, about the text's size, moving with it |
| **Edge**: same two fields | same as Chrome | same |
| **Discord**: the message box | `tier1`, probably `Document` with `aria=textbox/multiline` and `ro=yes` (the ARIA override), `font=gg sans/…`, `msaa=yes` | ghost at the end of your draft, matching Discord's text height |
| **Notepad** | `tier1`, Edit, `fw=Win32`, `gui=yes` (system caret) and `uia=…` | ghost at the caret; compare the two rungs |
| **Word** (if installed) | `tier1`, Document, `pats=Text+Text2+Value`, font name/size of the paragraph | ghost in the document font |
| **WoW**: press Enter, type in chat | the line stays `Wow.exe tier3(game profile) Window`, `caret=none`; a UIA call there takes 50–250 ms | **no ghost** (expected) |
| **Enpass**: click a password field, then its search box | `tier0(password manager)`, `pw=yes` on the password field, `before=-` (reads skipped), `gui=yes` | no ghost, ever |
| **Settings**: the search box | `SystemSettings.exe tier1`, Edit, `fw=XAML`, `pats=Text+Text2+Value`, `caret2=yes` | ghost at the caret |

Also check: the ghost vanishes when you click elsewhere or focus leaves; it never steals a click (click through it); your typing is never delayed; the `ms:` totals stay under ~10 ms once an app is warm, with `COLD` first lines of 10–50 ms. Report any field where the ghost is at the wrong place or size, or where `tier` is wrong.
