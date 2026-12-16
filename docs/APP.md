# APP: the resident tray app

What it is: `crates/app`, package `winautocorrect`, the always-running program of SPEC §1. A
low-level keyboard hook sees every key, the engine thread runs a small state machine over the
decoded keys and asks the correction engine (`crates/engine`, docs/ENGINE.md) after each letter,
and at the word boundary one `SendInput` replaces the word while the hook holds the keys that
arrive meanwhile. A context thread (UI Automation) says what field has the focus. A tray icon is
the control, and a settings window (§10) the place for every option. Built in M2
(docs/M2-PLAN.md): step 1 the app, step 2 the window.

Status: `[built]` everything below except what "Not done yet" lists. Nothing was run on the
desktop while building: every test is headless.

## 1. Threads

| Thread | File | What it does | Why its own thread |
|---|---|---|---|
| hook (`ll-hook`, above normal priority) | `sys/hook.rs` | `WH_KEYBOARD_LL` + `WH_MOUSE_LL`. Per key: ignore our marked events, track modifiers, hold real keys while a correction is in flight, pass shortcuts, `ToUnicodeEx` flag `0x4` with the foreground thread's layout, decide with `typing::hook_verdict`, push a 48-byte `Ev`. Mouse: button-downs only | Windows waits for this thread on every keystroke system-wide. Target < 50 µs; measured in M0 p50 2–12 µs |
| engine (`engine`) | `core.rs` | Owns `Engine`, `typing::Machine`, the composer, the injector, the learning saves, the hook's install state, the health rule, the probe. One channel of `Msg::Key` and `Msg::Cmd` | The hook must not wait for the engine; the engine must not block the tray |
| context (`context`, COM MTA) | `sys/context.rs`, `sys/uia.rs`, `sys/wowcap.rs` | `SetWinEventHook` (out of context) for foreground and focus changes, coalesced over 30 ms. Publishes a `Snapshot`: process identity first (product name from the version resource, else exe, else class; elevation), then the per-app rule, then, only if the rule allows, the UIA tier and password check. Also the verify step (UIA for tier 1, the WoW strip grab for tier 3, §11) | UIA calls take 1–50 ms (M0-context); never on the key path |
| hotkey (`hotkey`) | `sys/hotkey.rs` | `RegisterHotKey` for the toggle shortcut (Mosaic's thread); a failure is reported to the tray tooltip | WM_HOTKEY arrives on the registering thread |
| writer (`writer`) | `settings.rs` | Writes `settings.json`, `words.txt`, `learned.dat` atomically, newest bytes per path win | A flush never holds up the engine thread |
| layout (`layout`, transient) | `sys/layout.rs` | Learns a new layout's dead keys with `ToUnicodeEx` flag 0 (6–10 ms) | Flag 0 writes the kernel's dead-key state, shared with the app in front; never in the hook |
| sentence (`sentence`, below normal priority) | `second_look.rs` | The second look (§12): loads the sentence model once, re-reads the last words after each word, posts `Cmd::SentenceFix` | 50–150 ms per look; never on the key path |
| download (`download`, transient) | `sys/download.rs` | Fetches the engine data (§5) | Network is slow and blocking |
| ui (`ui`, started at the first open, parked between opens) | `ui/mod.rs` | The settings window: the one winit event loop, egui, the D3D11 painter (§10) | A window needs a message loop of its own; the tray thread must never wait on a frame |
| wow-scan (transient) | `ui/pages.rs` | Reads the WoW SavedVariables for the name import | Tens of MB of Lua text |
| main | `tray.rs` | The tray window and its message loop | A tray needs a window |

## 2. The keystroke path

Proven in M0 (`spikes/keys`), the numbers and rules kept (SPEC §4.2, §4.3, M0-keys).

1. **Hook.** A real key-down is decoded (`ToUnicodeEx`, flag `0x4`, the foreground thread's
   HKL read per key: ~1 µs, and a layout switch is seen at once). `hook_verdict` (pure, in
   `typing.rs`) swallows only: the boundary key (Space, Enter, `. , ; : ! ? ) ] } » "`) when
   `ARMED_SEQ == LAST_CHAR_SEQ`, i.e. the engine armed on the very last decoded key; Backspace
   while undo is armed and less than 5 s old; every key while HOLDING. Any other key-down
   disarms. Shortcuts (Ctrl, left Alt, Win; AltGr is text) pass and reset. Modifier keys and
   key-ups are not even pushed.
2. **Engine thread.** `Ev` → `compose::Composer` (dead keys) → `typing::KeyIn` →
   `Machine::key`. After each letter the machine runs `Engine::decide` on the word so far
   (`before` = the last 300 characters typed in this field, memory only). A `Replace` arms the
   hook with the letter's sequence number. If the engine ever falls behind, the boundary is not
   swallowed and the word is simply left alone (fail-safe).
3. **Correction.** `Action::Correct { backspaces, insert, boundary }`: one `SendInput` of
   Backspace × (differing tail) + the new tail as `KEYEVENTF_UNICODE` + the boundary. Space and
   Enter are replayed as the real key (vk + scan, so Enter still sends); punctuation is typed as
   Unicode inside the same call (exact whatever happened to Shift meanwhile). The hold spans the
   whole call; the hook aborts a hold after 40 ms (`hold_abort_ms`). Held keys are drained under
   the hold lock and replayed with `MARK_REPLAY` (real typing, never held again). Everything we
   inject carries `MARK_OURS`, which the hook never decodes, holds or counts. Modifiers still
   held (AltGr, Ctrl) are released around our Backspaces and pressed again after
   (`inject::release_held_mods`), so AltGr+Backspace never deletes a word. When a hold was
   aborted, keys typed after the swallowed one already reached the app: the edit is not made,
   the swallowed key itself is still sent (the boundary, the Backspace of an undo, the
   punctuation after a taken suggestion), and the field model starts over. A key is never lost.
   Caps Lock: the hook flips its own flag on each press (a low-level hook sees the key before
   Windows toggles the state).
4. **Backspace undo.** After a correction with no held keys, the very next Backspace within 5 s
   restores exactly what was typed plus the boundary; `Engine::on_revert`; the "Learned" toast
   when the outcome says it became permanent. No undo after Enter: the line may be gone.
5. **Retype revert.** The machine remembers where the corrected word sat. A word ended at that
   same position that equals the original typed word counts as a revert (no correction).
6. **Learning.** `on_correction` once the next word starts with no undo (or the field changes);
   `on_word_typed` with `TypingStats` (backspaces, longest pause) for each word left alone;
   `on_session_start` once at app start and after a `words.txt` reload. Saves are debounced (5 s
   quiet, 60 s at most) to the writer thread, and done synchronously at Quit. Incognito: the
   machine emits no learning at all.
5b. **Read-ahead** (2026-12-13, `typing.rs` `Machine::held`, `read_ahead`): a word the engine
   left as typed and ended by a space is kept. When the next word ends, with one space between
   them and the word unchanged, the engine decides it again with the next word as right context
   (`Context::after`: `htis morning` -> `this morning`). A change becomes
   `Action::ReadAhead`, queued as a `SentenceFix` (`read_ahead: true`, so it applies with the
   second look off): the same checks (the text there must still be the word, keys typed since
   are held and replayed, the rest is retyped) and the same Backspace undo. A word the engine
   corrected is kept too (`Held::shown` is the correction): the next word may switch it to
   another correction (`ofr` -> `of`, then `for` once `kids` is typed), never back to what was
   typed.
5c. **Two words together** (2026-12-15, `typing.rs` `pair`, `correct_pair`): while the word before
   is held, each letter first asks `decide_pair` (ENGINE.md §3.6: `un epomme`, `c'est a voir`).
   The boundary then sends one `Action::Correct` over both words, so a chat line sent with Enter
   is corrected too. `typed` is what the user typed even if the first word was corrected alone
   meanwhile (`unep` shown as `une`); one Backspace brings back both words. An undone or retyped
   pair stays as typed and neither half is learned as a word.
6b. **A space before punctuation** (2026-12-07, `typing.rs` `space_before_punctuation`): a space
   the user typed between a word and `.` or `,` goes (`word ?` -> `word?`), and before `? ! : ;`
   too unless the text is French (P(fr) > 0.5 keeps French typography's space). The mark already
   reached the app: two Backspaces, then the mark. The very next key may show the mark opened
   something rather than closed it, and the space comes back: a letter or digit (`.NET`, `.5`,
   `:30`, `:D`) or, after `:` / `;`, an emoticon character (`:)`, `;-)`, `:/`). `?!`, `...` stay
   tight. Only in Text and Chat fields.
7. **Resets.** Focus change, mouse button down, navigation keys (arrows, Home/End, PgUp/PgDn,
   Tab, Esc, Delete, Insert), shortcuts, IME (`VK_PROCESSKEY`), a layout change, and a composer
   out of step with the kernel. A reset clears the word and marks the context unknown: the engine
   then sees `", "` before the word, so it neither capitalises nor reads a previous word. (A
   3-letter typo right after a click is therefore left alone: the engine wants an attested bigram
   for short words. A longer typo is still fixed.)

**Address bars.** A field is `UrlBar` (nothing corrected, no bubble) when its UIA class is
Chromium's omnibox, or when it is an ARIA combobox in a web browser (`uia::is_browser`: chrome,
msedge, brave, vivaldi, opera, ...; a browser whose address bar is web UI, a site's search box).
In other Chromium apps a combobox is a message box with @-mentions (Antigravity's agent input,
VS Code's chat) and is corrected like any text field.

**Verify (Tier 1).** When the engine arms, the engine thread asks the context thread for the 200
characters before the caret (`CtxCmd::Verify`), read 15 ms later so the app has inserted the
letter. If the answer is back at the boundary and the text does not end with the word (or with a
prefix of it), no correction; the machine follows the field. Not back in time: Tier 1 still
corrects on the machine's own text (M0: 0.2–3.6 ms warm) and `verify_late` counts it.

**Verify (Tier 3, the WoW link).** In World of Warcraft under "Correct via link" (§11) the
engine thread sends `CtxCmd::VerifyLink` instead: the 12-bit hash of the machine's own last
token (the text since the last space, tab or newline in `before`, word included; never the
text) and the field's length when the model has followed it since empty. The context thread
waits 35 ms, grabs the addon's strip and answers through the same `Shared::verify` slot. Strict:
only a valid strip showing a chat or text box, cursor at the end, no `/command`, the same hash
(and length) lets the correction go; anything else, including no answer in time, skips it.

**Dead keys.** `compose.rs` is the composer of M0-keys §2.1 over the layout's own table: the
kernel's state is shared with the app and flag `0x4` reads it, so the hook sometimes sees the
already-composed letter and sometimes the plain base key (a burst). Both are accepted; dead +
dead gives both characters; dead + Space the spacing accent; dead + a non-composing letter both
characters at once (the separate-process run of 2026-12-04 caught `~`+t being flushed one key
late). Anything the model cannot follow (a longer flush, no character while a dead key was
pending) sets `desynced`, and the engine thread resets the word: no correction when in doubt.
Until a layout's table is learned, an accented letter after a dead key counts as composed.

## 3. Control

- **Tray** (`tray.rs`, `icon.rs`): icon states, told apart at 16 px: on (a solid purple square,
  white check), off (near-black, grey check), paused (near-black, purple check), incognito (purple
  square, hollow check), problem (near-black, red dot).
- **On/off notice** (`sys/notice.rs`): every switch (shortcut, tray click, menu) shows a small
  card in the bottom-right corner of the screen in use, "Autocorrect on" (purple) or
  "Autocorrect off" (grey) over the shortcut; it slides in, holds 1.5 s, fades. WowHelper's notice
  card in this palette: layered, click-through, topmost, never takes focus, its own thread. Left click: toggle (the `tray_click` setting: toggle,
  pause 1 h, settings). Middle click: pause 1 h. Menu: status line · Turn on/off · Pause 15 min /
  1 h / Until tomorrow (or Resume) · Off in *app* · Incognito · Recent corrections (last 10,
  click = revert, in memory only) · Download data… (only while data is missing) · Settings (the
  window, §10) · Open log · Quit. `TaskbarCreated` re-adds the icon. No timers: the pause
  expiry is a one-shot `SetTimer` only while paused.
- **Hotkey** Ctrl+Shift+Alt+K toggles. A registration failure is in the tooltip ("Shortcut: already
  used by another app").
- **On/Off** is saved (`enabled`), so the app comes back as it was left. A game in front under an
  Off rule, Off, paused, or a problem: the hook is **uninstalled** (zero cost while playing). The
  one exception is WoW under the user's "Correct via link" rule (§11): the hook stays in.
  "Off in this app" adds a user rule (product name, else exe) in front of the defaults and keeps
  the hook in (keys just pass).
- **Per-app rules** (`apps.rs`): user rules then the shipped defaults, first match wins, matching
  on product / exe / class (case-insensitive) and an optional title substring. Modes Off,
  Correct, Link ("Correct via link", WoW only, §11; serde-compatible with older files). Defaults: games
  off with unhook (Wow, Battle.net by product name, common launchers and games), password
  managers, RDP / VMs, LockApp / consent / LogonUI, terminals and code editors (off, one click
  to enable), chat apps (Discord, Slack, Teams, Telegram…) as `FieldKind::Chat` (Enter sends: the
  model empties after Enter).
- **Autostart**: `HKCU\...\Run\WinAutocorrect = "<exe>" --tray`, rewritten at each start while the
  switch is on. On by default since 2026-12-15; a settings file from before gets it turned on
  once (`start_default_applied`), then the switch is the user's. A copy run with
  `WINAUTOCORRECT_DATA` never touches the key.
- **Single instance**: a named mutex; `--quit`, `--toggle`, `--settings` and a second plain start
  reach the running one's tray window.
- **Health**: the hook times itself (`stats.rs`). If more than 1 % of callbacks in every busy
  second of a full minute (≥ 200 callbacks, ≥ 20 busy seconds) exceed `auto_off_us` (1 ms), the
  app sets a problem, uninstalls the hook, and says so in a toast. Turn on clears it. A probe
  (key-up of VK 0xE8, marked) goes out at most every 30 s, and only when the session had input
  since the last one (`GetLastInputInfo`, read after the probe since its own key counts); not
  seen within 150 ms → the hook is reinstalled. (Until 0.3.2 it went out every 30 s regardless:
  with the PC locked the probe cannot be delivered, and the hook was reinstalled every 30 s,
  over a thousand times a night.)

## 4. Files on disk (`%LOCALAPPDATA%\WinAutocorrect\`)

| File | What | Format |
|---|---|---|
| `settings.json` | Settings, nothing personal (`settings.rs`) | JSON, `#[serde(default)]`, no BOM, atomic writes |
| `words.txt` | The user's list: `word`, `Word!`, `typed => intended`, `#` comments | Plain text on purpose; reloaded when its time changes (checked at most every 5 s while typing, and when the settings window gets the focus) |
| `learned.dat` | `Personal::learned_text()` | `WACL1\n` + DPAPI (this Windows account only) |
| `phrases.dat` | `Phrases::to_text()`: the word sequences for suggestions, global and per app (§13) | `WACL1
` + DPAPI, saved with `learned.dat` |
| `learned-words.txt` | The export from Privacy & data (word, source, count, group) | Plain text, written on demand only |
| `WinAutocorrect.log` | Rotated at each start (20 kept) and past 8 MB | Never a typed character; app names, counts and timings only. `--verbose` or `verbose_log` adds per-decision timings |
| `data\` | The engine data when downloaded (§5) | The 8 files of docs/ENGINE.md §7 + `licenses\` + `data-manifest.json` |

`WINAUTOCORRECT_DATA` overrides the folder; tests get a throwaway one.

## 5. Engine data

Looked for, in order: `data\` beside the exe, `%LOCALAPPDATA%\WinAutocorrect\data`, the repo's
`data\build\bin` (development). Nothing found: the tray says "problem: data missing", the hook
stays out, and the menu offers **Download data…**. With `auto_download_data` (on by default) the
download starts by itself at start-up, with a balloon ("Getting WinAutocorrect ready"); the engine
loads when it is done. The repo's `data\build\bin` is used only by an exe still inside this repo's
`target` folder, so a published copy never reads the build machine's paths.

The download (`data.rs`, `sys/http.rs`, `sys/download.rs`): `data_url` (a setting; empty means the
project's public release, `https://github.com/Mimezu/WinAutocorrect/releases/download/data`) + `/data-manifest.json` = `{ version, files:
[{ name, bytes, sha256, zst_bytes? }] }`. Each file whose size or SHA-256 differs is fetched as its
asset (`lexicon.fst.zst`, `licenses-SCOWL.txt.zst`: a release asset has no folders) into
`<asset>.part`, resumed with a `Range` request when a part is already there, decompressed,
verified, renamed atomically. Progress is in the tray tooltip (and the settings page later). When
everything is in place the engine loads without a restart. `--download-data` does the same from a console
(tested 2026-12-05 into an empty folder: 16 files, 30.7 MB in 4.6 s, every SHA-256 equal to the
local build; a second run needs 0 files). WinHTTP follows the https redirect to
`objects.githubusercontent.com`; a 3xx that still comes back is followed by hand. SHA-256 is
hand-written (no crate in the cache does it; checked against FIPS vectors and `sha256sum`).

Making a release package: `target\iter\pack-data.exe [--out DIR] [--version V] [--no-zst]`
writes the manifest and the assets (zstd level 19: 87.9 MB → 30.7 MB, 20 s) into
`target\data-package`. Upload every file of that folder to the `data` release
(`gh release upload data target/data-package/* --clobber`); a fork can point `data_url` at its own
release (`https://github.com/<user>/<repo>/releases/download/<tag>`).

**The sentence model** (since 0.2.0, 2026-12-07) comes the same way, from the same release:
`sentence-manifest.json` lists llama.cpp b12774's `llama.dll`, `ggml*.dll` (Vulkan and every CPU
variant: ggml picks one at run time), `libomp.dll`, the Visual C++ runtime (`msvcp140.dll`,
`vcruntime140.dll`, `vcruntime140_1.dll`: app-local, so a PC without the VC++ Redistributable
works; `LOAD_WITH_ALTERED_SEARCH_PATH` makes `llama.dll` take them from its own folder), the
`.gguf` and the licenses, 26 files, 680 MB, 623 MB to transfer (the model is not worth
compressing: `pack` keeps an asset plain unless zstd saves a tenth). They go to
`%LOCALAPPDATA%\WinAutocorrect\sentence`, which `second_look::model_files_for` already searches;
`llama.dll` is the manifest's last file, so a cut download never looks complete. The download
runs after the dictionaries (correcting starts first), at start-up when the data is missing, or
alone when only the model is (sentence check on, `auto_download_data` on, not a dev build).
`Cmd::ModelReady` starts the second look without a restart. `--check-sentence` loads it once and
prints where, on which backend, how fast, and which `msvcp140.dll` was used.

Tested 2026-12-07 as a fresh install (a copy of the exe outside the repo, an empty
`WINAUTOCORRECT_DATA`, the package served on 127.0.0.1): the tray app downloaded the dictionaries
(23.5 MB), started correcting 0.75 s after start, then the model (623.1 MB), and the second look
loaded on Vulkan 7.7 s after start; `--check-sentence` showed the bundled `MSVCP140.dll` and the
CPU path (`second_look_gpu: Off`) worked too.

Making it: `python tools/release/stage_sentence.py` lays out `target\sentence-stage`, then
`pack-data --sentence target\sentence-stage` adds its manifest and assets to
`target\data-package`.

**Updates** (since 0.3.0, `sys/update.rs`, setting `auto_update`, on by default; Settings ›
Privacy & data › Update automatically). A minute after start and every 6 hours, the update
thread reads `api.github.com/repos/Mimezu/WinAutocorrect/releases/latest`:
- the dictionaries and the sentence model first: when the release's manifest differs from the
  one in the folder, the changed files go to `data\.next` / `sentence\.next` (the files in use
  cannot be replaced), the manifest last; `download::apply_staged` moves them in at the next
  start, before anything opens them. Only for packages that were downloaded (a manifest in the
  folder); a staging cut short resumes at the next check. When the release has no newer exe
  (a data-only release), the app restarts itself for a complete staging (since 0.3.1): once
  the user is away, as below, it starts its own exe with `--after-update <pid>` and quits; the
  new process moves the data in and toasts "Now using the new dictionaries".
- a newer version (`tag_name` above `CARGO_PKG_VERSION`, not a draft or pre-release) with a
  `WinAutocorrect.exe` asset and its `digest` (GitHub's SHA-256): downloaded to
  `WinAutocorrect.exe.new`, refused unless size and SHA-256 match. Then it waits until nothing
  was typed or clicked for 2 minutes (`GetLastInputInfo`) with no game in front, renames the
  running exe `.old` (allowed while it runs), moves the new one in, starts it with
  `--tray --after-update <pid>` and quits (saving as at any Quit). The new one waits for that pid
  to end before taking the single-instance lock, moves staged data in, toasts "updated to X",
  and removes `.old` at its first check. Any failure puts the old exe back.
- the tray's **Check for updates** (or `--check-update` to the running one) does it now, without
  waiting for the user to be away, and says when it is up to date.
- never in a dev build (an exe inside this repo's `target`), unless `WINAUTOCORRECT_UPDATE_API`
  names a test release.

Tested 2026-12-07 with a fake release on 127.0.0.1 (`WINAUTOCORRECT_UPDATE_API`) and a profile
whose dictionaries were made one version old: `--check-update` staged the changed file, fetched
and verified the exe, swapped, and the new process ran 30 ms later and moved the file in; the
same with a wrong digest: "size or SHA-256 differs", nothing installed.

## 6. Flags

```
WinAutocorrect.exe                        start (a second start wakes the running one: its settings open)
WinAutocorrect.exe --tray                 start hidden (what the Run key uses)
WinAutocorrect.exe --quit                 quit the running one
WinAutocorrect.exe --toggle               turn the running one on or off
WinAutocorrect.exe --settings             open the running one's settings window
WinAutocorrect.exe --settings-only [PAGE] the settings window alone (§10.6): no hook, tray or hotkey
WinAutocorrect.exe --download-data        download the engine data (then the sentence model) and exit (§5)
WinAutocorrect.exe --check-sentence       load the sentence model once, say where and how fast (§5)
WinAutocorrect.exe --check-update         the running one checks for a new version now and installs it (§5)
WinAutocorrect.exe --after-update PID     the updater's restart: waits for PID to quit first (§5)
WinAutocorrect.exe --verbose              per-decision timings in the log (never the text)
```

## 7. Tests

- `cargo test -p winautocorrect`: 87 unit tests (the machine with a table decider and a hook
  model, the composer in both kernel orders, rules, settings, store, stats, names, sha256, the
  manifest, packing; the WoW link decoder, hash, verify decision and the addon's shared vectors;
  the settings window's resets, search, pages, import list, the addon copy, toasts, theme
  contrast, the hotkey recorder) and the **replay test** (`tests/replay.rs`, 12 scenarios): a fake hook
  running the real `hook_verdict`, the composer, the machine, the real `Engine` from
  `data/build/bin`, and a fake app with a caret that applies the actions. It skips with a message
  when the data is missing.
- Tests that touch Windows do so without input or windows: DPAPI round trip, reading the Run key,
  learning the current layout on the test's own thread, our own process name.
- `cargo clippy --workspace --all-targets` is at zero warnings.

## 8. How to run it (later, when not playing)

1. Build: `cargo build --release -p winautocorrect` (or `--profile iter`).
2. Start `target\release\WinAutocorrect.exe` from the repo root, so it finds `data\build\bin`
   (or copy `data\build\bin\*` into a `data\` folder beside the exe).
3. The purple check appears in the tray. Open Notepad, type `teh cat ` → `The cat `. Press
   Backspace right after a correction → the typed word is back.
4. Right-click the icon for the menu; Ctrl+Shift+Alt+K toggles; the log is under Open log;
   Settings opens the window (§10), closed with Esc.
5. WoW in front: the tooltip shows the app, the hook is out (the log says `hook removed`), unless
   Apps › World of Warcraft is "Correct via link" (§11).
6. Quit from the menu (or `WinAutocorrect.exe --quit`): the learned data is saved first.

## 9. Not done yet

- `english`, `french`, `layout_hint` are stored and shown on the Languages page with the note
  "Takes effect in a later version": the engine has no variant switch yet.
- The translate shortcut row says "Arrives in M4" (disabled).
- Window words (M3): `window_words: None`.
- Tier 2 fields correct on the machine's own text only (no verify), as designed.
- `sys/diag.rs` (Mosaic's hang watchdog) was left out: nothing in M2 can hang the UI thread.
- The settings window remembers its size, not its position (Windows places it).

## 10. The settings window (M2 step 2)

`crates/app/src/ui/`: `mod.rs` (the thread and the event loop), `gfx.rs` (WowHelper's D3D11
painter; the two shaders are compiled by `build.rs` into `OUT_DIR/*.dxbc`), `theme.rs`
(Mosaic's palette, fonts from `%WINDIR%\Fonts`, style, the small widgets), `settings.rs` (pages,
the `ROWS` table, cards, search, reset dots, confirm modals, live apply), `pages.rs` (the
controls that are not a plain option), `toasts.rs`. Win32 helpers in `sys/window.rs` (dark title
bar, early dark paint, the DPI subclass, the move watch, the working set). `build.rs` also
renders `icon.rs` into an `.ico` and embeds it as the exe icon (embed-resource).

### 10.1 Thread and life cycle

The window lives on its own `ui` thread, started at the first open. winit allows one event
loop per process, so the thread builds it once (`with_any_thread`) and runs it with
`run_app_on_demand` per open. Each open has its own egui context: egui hands its font texture
(everything is drawn from it) to the painter once per context, so a context kept for the second
window left it empty (0.1 to 0.3.3, fixed 2026-12-15). A lost GPU device (driver reset) gets a
new device and context under the same window (`new_device`). When the window closes the loop exits and the thread parks on
its channel. Closing hides the window first, then lets the loop turn once more before it exits:
winit destroys a dropped window through a message it posts to itself, and a loop that exits at
once leaves the window on screen unanswered (Windows then reports the app as not responding and
kills it; seen 2026-12-06). Closed: no window, no timer, no frame, a parked thread. Open: 0 frames when
nothing changes. Frames come from input, from egui's `repaint_delay` (the switch animation,
a toast's fade, the Advanced page at 2 Hz, a download's progress at 4 Hz, the words editor's
1 s save delay), or from a worker's `ui::wake()`. Moves draw nothing (Windows drags the
picture); a covered or minimized window draws nothing. The first frame is drawn before the
window shows (no white flash); the class brush is BG for the paint before the GPU is up.

Opened by: the tray's Settings item (or a left click when `tray_click` = Settings), `--settings`,
a second plain start, and on the first run the balloon's wording points at it. Tray › Quit
closes it (`ui::quit`) before the engine thread saves.

### 10.2 Pages and rows

One `ROWS` table (`settings.rs`): page, group, label, description, extra search words, kind
(Inline / Wide / Whole), reset fn, control fn. A changed option gets the accent dot (click =
reset); "Reset section" and "Reset all settings…" confirm first and list what changes; options
without a reset fn (lists, buttons, health) are never reset. The search needs every typed word
in label + description + extra words + group + page title; hits are marked. Esc closes (first
clears the search), Ctrl+F focuses the search, ↑/↓ change page when nothing has focus, a
shortcut being recorded takes every key.

| Page | Rows |
|---|---|
| General | Correct as I type (on/off; shows the problem line and the app in front) · Pause (15 min / 1 h / until tomorrow, Resume) · Start with Windows · Left click (tray) |
| Correction | Strength (Careful · Balanced · Bold, docs/research/M2-strength.md) · Typos · Accents · Capitals · Sentence capitals · Accents across languages · Reverts before a word is left alone (1-5) · Check the field before correcting (UIA) |
| Languages | English variant · French · Layout (each noted "Takes effect in a later version") |
| Names & words | `words.txt` editor (plain text, saved 1 s after the last edit, re-read on focus when hand-edited, "Open in editor") · Learned words (search by word / source / group, source, count, last seen, forget one, remove a group with confirm) · WoW character names (root path, Scan on a worker, the list with counts and checkboxes, All / None, "Add N names"; nothing saved before the click) |
| Apps | World of Warcraft (Off / Correct via link, the note about the addon, "Install the WoW addon" with its result line, the Autocorrect Forever note when the link reported it; §11) · Per-app rules: yours (Off / Correct chips, remove), the running apps (top-level windows' processes, "Correct here" / "Off here", the default that applies), the defaults by kind (collapsible; Terminals and Code editors have "Enable all" / "Turn off again", one user rule per exe, and a per-app "Enable") |
| Shortcuts | Turn on or off (Mosaic's recorder: "Press shortcut…", Esc cancels, Delete clears; the registration error under it) · Translate the sentence ("Arrives in M4") · In this window (keycaps) |
| Privacy & data | Incognito · Forget everything learned (confirm) · Export learned words (`learned-words.txt`, shown in Explorer) · Data folder (Open folder) · Data on disk (the manifest's version, else "development build", and the folder) + Download / check (progress bar, the download's state) · Download automatically (`auto_download_data`, on: a fresh install fetches the data at start) · Download address (`data_url`) |
| Advanced | Live (hook installed / callbacks / reinstalls, hook time avg/max/slow, queue now/max, corrections / undone / retyped / words typed since start, send times and holds, field check, WoW link ok / no link / mismatches, probes, memory working set / private, the app in front, uptime; 2 Hz while visible) · Turn off when the hook is slow (0.5-5 ms) · Hold keys at most (20-150 ms) · Verbose log · Log file (Open log) |

### 10.3 Live apply

Each frame clones the settings, draws, and if anything changed writes the whole struct back
into `Shared::settings`, saves (writer thread) and sends `Cmd::SettingsChanged`; the on/off
switch also sends `Cmd::SetOn`. The engine thread then re-applies (filter, incognito, hotkey,
autostart, thresholds, verbose). The engine thread also writes settings (rules from the tray,
`enabled` from the hotkey): a frame's write-back wins over a concurrent write only in the same
frame in which the window changed something, which is accepted.

### 10.4 What goes through the engine thread

Everything that lives in the engine's memory is asked over `Cmd` and answered on a channel the
window waits on briefly (700 ms): `LearnedList`, `Forget` (a word, a group, everything),
`ImportNames { group, names }` (`Source::Imported`, group `WoW`), `KnownWords` (which import
candidates are lexicon words or already known: they drop out of the list), `ReloadWords`
(after the editor saved `words.txt`), `ExportLearned`. The WoW scan runs on its own thread
(files, harvest, then `KnownWords`), and wakes the window when done.

### 10.5 First run

When `wow_import_offered` is false and the WoW install root (`wow_root`, else
`C:\games\World of Warcraft`) has a client folder: the app shows a balloon at start and sets
the flag; if the window opens while the flag is still unset (`--settings-only`, or a start
without a tray), it shows a toast with a clickable "Import" that opens Names & words and starts
the scan. The page has the Scan button in any case.

### 10.6 Visual checks: `--settings-only`

`WinAutocorrect.exe --settings-only [PAGE]` runs the window alone on the main thread: the
engine is loaded (the lists and the import work), the writer and engine threads run, but
`Shared::no_hook` keeps the hook out, and no tray, hotkey or context thread is started. It
skips the single-instance check, so it runs beside the resident app, appending to the same log.
It reads and writes the same `settings.json`, `words.txt` and `learned.dat` as the resident
app: set `WINAUTOCORRECT_DATA=<scratch folder>` to keep it apart (an empty folder gives the
first-run offer toast; copy a `settings.json` with `"wow_import_offered": false` to see it with
real settings). PAGE: general, correction, languages, words, apps, shortcuts, privacy, advanced.
- The probe only goes out after input (`GetLastInputInfo` moved since the last probe): Windows
  removes a hook only when it is slow on an event, so without input there is nothing to check.

## 11. World of Warcraft: "Correct via link"

Why and how, in full: docs/research/M2-wow.md (the design) and docs/WOW-LINK.md (the protocol).
WoW exposes nothing to UIA and every UIA call stalls the game, so the shipped default keeps the
hook out while the game is in front. The link is the opt-in: a tiny in-game addon,
`WinAutocorrectLink` (`addons/WinAutocorrectLink/`, shipped beside the exe as
`addons\WinAutocorrectLink` in a release), paints 11 cells of 2 × 2 physical pixels at the
top-left corner of the game's client area: a header (magenta, cyan, yellow) and 24 bits (focus
kind, cursor at the end, `/command`, Autocorrect Forever loaded, text length mod 64, the low 12
bits of FNV-1a 32 over the last token, even parity). The app corrects in WoW only while that code
says a chat (or plain text) box has the keyboard and shows the very token it is correcting.

- **Mode.** `Mode::Link` in `apps.rs`. Apps › World of Warcraft › "Correct via link" adds one
  `Link` rule per game exe (`Wow.exe`, `WowClassic.exe`, `WowT.exe`, `WowB.exe`; kind Game) in
  front of the user's rules (`apps::set_wow_link`); Off removes them and the shipped default
  (Off, hook out) applies again. With the default, nothing changes from before.
- **Snapshot.** The context thread resolves the rule from the process first, as for every game.
  A `Link` rule makes the snapshot tier 3 (`tier_why` "wow link") with field `Chat` (Enter
  empties the model) and never touches UIA for that window. `Snapshot::via_link()` is
  `mode == Link && tier == 3`; the hook stays in (`Resolved::unhook` is false for a mode that
  corrects).
- **Verify.** `wowlink.rs` (pure, tested with the addon's `tests/vectors.txt` both ways):
  `decode` thresholds each channel at 128, rejects a buffer too small, a wrong header, a cell
  whose four pixels disagree, odd parity; `token_hash12(text)`; `check(link, our_hash, our_len)`
  → Ok / NoLink / Mismatch. `sys/wowcap.rs` grabs the 22 × 2 px at the client corner of the
  foreground WoW window with GDI `BitBlt` + `GetDIBits` (WowHelper's `screen.rs`; exclusive full
  screen reads black = no link). The process is made per-monitor DPI aware at its first line
  (`wowcap::dpi_aware`, before any window) so those coordinates are physical pixels. The flow is
  §2 "Verify (Tier 3)". Outcomes are counted (`link_ok`, `link_none`, `link_mismatch`) and shown
  on Advanced › Live as "WoW link".
- **Learning.** In link mode `Learn::WordTyped` is dropped: with the chat closed the letters are
  movement and abilities. Corrections and reverts, which the strip confirmed, still teach.
- **Autocorrect Forever.** When a decoded strip says it is loaded, the log says so once, and
  `Status::acf_seen` makes the tray tooltip and the Apps page show: "Autocorrect Forever also
  corrects WoW chat; turn one off to avoid double fixes."
- **Install.** "Install the WoW addon" copies the addon's folder (not `.git`, not `tests`) to
  `<wow_root>\_forever_\Interface\AddOns\WinAutocorrectLink\` and writes nothing else
  (`pages::copy_addon`). `wow_root` is the Names & words setting (default
  `C:\games\World of Warcraft`).
- **Checking it in the game** (M2-wow): enable the addon, `/reload`, `/wal` prints its state;
  set Apps › World of Warcraft to "Correct via link"; in chat type `teh ` → `the `, Backspace
  right away → `teh ` is back; `c'est ca ` → `c'est ça `; with chat closed walk and use
  abilities (nothing changes); in the macro editor nothing is corrected. Advanced › Live counts
  the link outcomes; `--verbose` logs each decision (never the text).

## 12. The second look (sentence model)

`second_look.rs` runs the sentence crate (`crates/sentence`, docs/research/M3-sentence.md) beside
the engine: after each word the engine thread posts the text before the caret (`Machine::snap`:
the field model's epoch, the absolute position of its first character, the text, whether what
came before is unknown); the `sentence` thread reads the words that now have two words after
them (each word once, by an absolute "read up to here" mark, so a request it skipped for a
newer one leaves no word unread) and, after a 600 ms pause, the last words too (without moving
the mark: they are read again once their right context exists).

What it weighs for a word (all in `crates/sentence`, the app only passes `Config::default()` and
the French switch): the confusion table (their / there, a / à), the engine's spelling candidates,
and, since M3b (docs/research/M3b-grammar.md), the other forms of the word itself: dog / dogs,
walk / walks / walked, is / are, go / went / gone; in French petit / petite / petits, mange /
manges / mangent, allé / allée / aller / allez. So it also repairs `two dog`, `the people is`,
`he has finish`, `les enfant`, `ils mange`, and a typo the engine fixed to the wrong form
(`verifies` for `verify`). A rare two-letter English word (under 30 per million, which the engine never
touches) is weighed against its frequent one-letter neighbours (at least 100 per million and
20 times its own frequency): `a lo of` becomes `a lot of`, `Lo and behold` is left. The model reads one fixed line before the user's text ("Here is a
text written in correct English…"), which makes it stricter about grammar. Cost: it is asked
after about one word in three instead of one in ten (about 70 ms each on this PC's CPU, on its
own below-normal thread).

A fix goes back as `Cmd::SentenceFix { epoch, at, old, new, pairs }`. The engine thread:
1. leaves it when a pair was undone this session, or the typed word is one of the user's words;
2. starts a hold (`hook::begin_hold`), so keys typed now wait;
3. if keys that reached the app before the hold are still unread by the machine, replays the
   held keys, lets those keys through the machine first and retries the fix (up to 20 times,
   3 s);
4. `Machine::sentence_fix` refuses it when the field model started over (focus, click,
   navigation key, a chat line sent: a new epoch), when the text from the word is no longer
   what was read, or when more than 60 keys would be retyped;
5. otherwise sends Backspace back to the first difference and retypes from there, the word in
   progress included, replays the held keys and releases the hold.

Backspace as the very next key (when nothing was being typed after it) puts the typed words
back and suppresses those pairs for the session. A fix teaches the engine nothing and is
listed under Recent corrections. Off in WoW, in code, address and password fields, and with
Typos off. English only unless Settings › Correction › Sentence check in French is on.

Added 2026-12-06 (the Neon pass, reviewed):
- More confusion pairs: form/from, were/where, of/off, quiet/quite, weather/whether, hear/here,
  know/no, new/knew, right/write, whose/who's, passed/past, accept/except, advice/advise,
  peace/piece, want/went; ce/se, c'est/s'est, la/là, mais/mes, ça/sa, sans/s'en, quand/quant,
  ni/n'y, si/s'y. `he don't` -> `he doesn't` (negated contractions pair by number). `a hour`
  -> `an hour`, `an user` -> `a user` (by sound). An unknown two-letter word gets its
  neighbours (`yu` -> `you`).
- A function word typed twice is deleted (`the the dog` -> `the dog`), only with a word after
  it to judge by, read in the language of the last look; repeats that are often right are
  never touched (`that that`, `is is`, `had had`, `nous nous`, `vous vous`).
- A look whose candidates are only other forms of the word first scores the word alone; with
  no candidate close, it ends there (two passes saved). The language of the model's opening
  line is sticky (French until P(fr) ≤ 0.35, English until ≥ 0.65), so its cache stays.
- The words the user backspaced over are read again (`dirty_from`); a pair the user undid is
  never proposed again in the session; a fix across a line break is refused.

Added 2026-12-14 (speed, docs/research/speed-plan.md):
- **Word-pair screen** (`Config::pair_screen`, -4): in English text, before the model is asked,
  each candidate is scored with the engine's own word pairs (the word before and the word
  after); when none comes within 4 (natural log) of the typed word, the look is skipped. A look
  with a grammar candidate (agreement, participle, another form of the word) or a candidate the
  dictionary does not know is always asked. On web, private web, test and dev: the same fixes
  and the same false changes, with 45-50 % fewer looks on web text (model time per boundary
  8.9 -> 3.7 ms).
- The model's compute buffer is sized for 64 tokens (`n_ubatch`, was 512): about 260 MB less
  RAM or VRAM, same decisions. The log-softmax over the 151k-token vocabulary is branch-free
  with AVX2 (0.29 -> 0.12 ms a row, bit-identical).
- One pass for every candidate: the text before the word and its last token are decoded once,
  shared by all candidates, each candidate on its own sequence (`Llama::score_pass`; tested
  against the one-pass-per-candidate reference, `tests/llama_paths.rs`). sent-eval
  2026-12-06: p50 44 ms, p99 145 ms per asked boundary (was 69 / 179 ms), the same fixes and
  false changes.
- `second_look_gpu` (settings.json only: Auto, Off, On): Auto runs the model on the Vulkan GPU
  unless a game is in front. A game that stays in front 30 s gets the GPU back (the model is
  freed); nothing loads in the game unless a look is asked for there, then on the CPU. Out of the
  game, the GPU model loads after 2 s (an alt-tab through the desktop loads nothing). Before
  2026-12-07 every alt-tab reloaded the model twice (48 times one evening, 0.3–0.8 s each).

Added 2026-12-13:
- **Real-word candidates** (`Kind::RealWord`): a known lowercase English word also gets the
  engine's real-word neighbours (`Engine::real_word_alternatives`, the noisy channel of
  ENGINE §3.5, up to 4, any llr ≥ 0), so the model judges the slips the engine is not sure
  enough to change alone (`ans` / and, `form` / from). Own margin (`margin_real_word`: 5, then
  7.5, see below) and a lead over the runner-up, like spelling.
- **Number and verb-form cues** (`numcue.rs`): on everyday text the model changed singular and
  plural on its own taste (web set: 5 right, 32 wrong). A number change (dog/dogs, is/are,
  start/starts) is now weighed only when a word before it asks for it: a determiner or count
  (`a`, `every`, `these`, `two`, `how many`, `a lot of`), a subject pronoun (`it start`,
  `they is`, past an adverb: `she always have`, `you really is`), `this`/`one` before a be/have
  verb, a name (`Fred were`), or a plural-looking noun before is/was/has (`the people is`).
  `I` takes the plain form, so `I walks` is never offered. A verb-form change (walk / walked /
  walking, see / seen) needs its auxiliary: -ing after a be form, a participle after have or be,
  the plain form after a modal or `to`, a past form only with a past word in the sentence
  (`yesterday`, `was`, `ago`, …). Two joined subjects (`a clean and redlined version are`)
  give no cue. Settings for tests: `number_cue`, `verb_cue`.
- Measured (sent-eval with the model, 0.6B): web set 95.3 % -> 95.8 % exactly right, second-look
  false changes 42 -> 23 in 69,425 clean words; verb-form changes 14 right / 22 wrong -> 10 / 2,
  number 3 / 6 (five of those six fix a real error of the source text: `these supplement`,
  `a classic movies`), real-word 14 / 3. Web-private 94.3 %, 12 false. Default suites 90.7 %
  (unchanged), second-look false changes 6 -> 3, number 77 right / 0 wrong.

Added 2026-12-13, fewer false changes (web set: 22 false changes in 69,425 clean words, read one
by one; `sent-eval --log` has the scores of every look):
- **What the 22 were.** 10 repair a mistake of the source text itself (`these supplement`, `on a
  island`, `closed of to the public`, `a classic movies`, `postor`): right changes the test set
  counts as false. They are listed in `data/eval/web_en_accepted.tsv`; sent-eval still counts
  them and says how many of its false changes are on the list. Of the 12 others: 5 are one
  sentence five times (`adw launcher` -> add: an app's name, unknown to the dictionaries), 2 a
  last word with nothing after it (`upgrading too` -> to), 2 a word read after a mistake the
  engine left in the sentence (`too buys talking`, `the see that America has sown`), 3 a word
  that was right and rare in its use (`I died like 30 times` -> did, `fino horses` -> fine,
  `to be worked everyday` -> working). For most kinds no margin separates them from the right
  changes: it already sits where one false change less costs several right ones.
- **An open end waits** (`open_end_min`, 3): at the last word of the text, with no punctuation
  and no line break after it, the model cannot tell a finished sentence from one that goes on,
  and `to …` always beats `too`. A change between two dictionary words there (set, real-word,
  rare-word) is read a second time with a full stop after the word (on the cached text: one
  short pass) and must lead by 3 there too; otherwise it waits for the words after it (the word
  is read again when they come). `I won't go their` still changes at once.
- **A second reading** (`second_slack`, 4; English; spelling, set, rare-word and real-word
  changes): a change the rule decided is read once more, the word's sentence alone after the
  line "Chat messages between friends:", and is made only if the winner still leads there by its
  kind's margin less 4. A real mistake is one under any heading; a name or a short form that
  loses to a dictionary word only in "a text written in correct English" is not (`adw` leads
  by 10.5 in the first reading, 0.6 in the second). It runs beside the cache
  (`Lm::score_aside`, `Llama::aside_pass`: the other text goes on the variants' sequences,
  sequence 0 keeps the user's text), only when a change was decided: under 200 times in the
  web set's 72,500 boundaries. The forms of one word (number, verb form, agreement) are not
  read twice: their test is the cue before them, and their leads are too close to this line.
- **Margins**: `margin_rare` 6 -> 8.2 and `margin_real_word` 5 -> 7.5. On the four sets together
  (web, web-private, default, held) the right rare-word changes start 2.4 above the old margin
  and the false ones, `fino` apart, end at 2.0; for real-word, 4 of the 6 false changes and the
  one wrong fix sit less than 2.5 above it, with 2 of the 31 right ones (`foo` -> food, `cosy`
  -> cost, now left).
- Measured (sent-eval, 0.6B, CPU): web 95.8 % -> 96.0 % exactly right, second-look false
  changes 22 -> 13, of which 10 on the reviewed list and 3 not (`too buys`, `fino`, `worked`);
  real-word 13 right / 3 wrong -> 11 / 0, set 41 / 6 -> 41 / 4, spelling 74 / 13 -> 74 / 8.
  Web-private 94.4 % (one row more), 12 -> 11 false. Default suites 90.7 %, 3 false, every
  kind's count unchanged. Held set (298,244 clean words; only its rows with a change were run
  again, `--ids`): 43 -> 36, rare-word 4 -> 0, real-word 4 -> 2, set 13 -> 12; read by hand,
  16 of the 43 repair the source text. What is left on the web set cannot go below 5 without
  giving up right changes: the 10 repairs, and 3 words no score tells from a mistake.
- Tried and left out (numbers in the logs of that day): one margin for all kinds or a higher
  one per kind (each false change removed costs several right ones); the same second reading
  with no opening line, or with "exactly as it was typed" (they take right changes first); the
  mean or the smallest of three readings; asking the candidate to be likely in itself, the
  number of tokens of the typed word, the typed word's frequency (only `died` moves).

Added 2026-12-13, CPU (measured with a prediction after a 400 ms pause, CPU backend):
- **No busy-waiting.** The CPU backend's OpenMP runtime (`libomp.dll`) kept its worker threads
  spinning 200 ms after every pass: 1.6 s of CPU per prediction for 26 ms of work on 8 threads.
  `Llama::load` sets `KMP_BLOCKTIME=2` (unless the user set it): the threads stay awake between
  the passes of one look and sleep after it.
- **4 threads** (half the logical processors, at most 4): 34 ms a prediction against 26 ms on 8,
  0.13 s of CPU against 1.6 s (and 0.27 s for 8 threads without the spin).
- **Below normal, all of them.** The OpenMP workers start at the model's first pass at normal
  priority, whoever asked. `load_reviewer` makes one prediction right after loading and sets
  the threads that appeared during it below normal (`lower_new_threads`, ToolHelp snapshot),
  and checks again after the first three looks or predictions (on the Vulkan GPU the warm-up
  starts no CPU workers: 0 at load); the log says how many.
- **Freed when idle**: no look and no prediction for 10 minutes frees the model (0.8 GB); the
  next word typed loads it again (about 0.7 s, off the typing path). The log line says how many
  looks and predictions it served and the seconds of model work.
- **A reading window that moves in steps** (`review::left_start`): past `max_left_chars` (600),
  the model reads from an anchor that moves by 300 chars at a time in field positions
  (`Env::origin`, `SuggestReq::abs0`), so the cached prefix holds for about 50 words; before, the
  start moved with the sentences and every move read 600 chars again. Long text, a prediction
  after every word: 42 -> 31 ms mean, passes over 80 ms 18 -> 2 of 350.
- The hook holds up to 256 keys during a correction (was 64, and a key past that was dropped);
  past 256 it stops holding, as on the 40 ms timeout.

The model: `llama.dll` and one `.gguf` in `sentence\` beside the exe or in the data folder;
an exe still in the repo's `target` uses the M0 bench download (`spikes\bench\dl`, git-ignored).
It is not part of the data package yet (about 640 MB with the DLLs): a published exe without it
says "The sentence model is not installed" on the row. Memory: about 0.8 GB while on; turning
the row off unloads it. The thread has its own `Engine` over the same mapped data, with the
user's words mirrored from the engine thread at each learned-data save and words.txt reload.

## 13. The suggestion bubble

`sys/bubble.rs`, ranked by `Engine::suggest` (docs/ENGINE.md §9). After every key the engine
thread asks for up to three words for the caret (`Machine::suggest_context`: the text before the
word and the word so far) and offers them with the key's hook sequence number, or takes the card
down. Nothing is asked in games, under the WoW link, in code, address-bar or password fields.

After a space, when the sentence model is loaded, the engine thread also asks it for the next
word (`second_look::Job::Suggest`, `Reviewer::predict_next`: up to 3 words with p ≥ 0.18, or a
two-word guess like "let me"). Its words come after the dictionary's (`Cmd::NeuralSuggest`) and
are dropped when the user typed on, the field changed or the place no longer allows a bubble.
For the key whose card is on screen they join it in place: the highlight and the armed keys
stay (`hook::extend_suggest`). For a key the user has typed past they change nothing.

The `bubble` thread shows the card after a 120 ms pause (at once when one is already up, so
typing on updates it in place), under the caret (GetGUIThreadInfo, else UI Automation: the right
edge of the character before the caret; no caret, no card), above it near the screen's bottom.
Only once the card is on screen does it arm the hook (`hook::arm_suggest(seq)`): Tab is
swallowed only when the last key down was that very key (`LAST_DOWN_SEQ`), so a key typed while
the card was drawn lets Tab through as Tab. Shift+Tab (`hook::Kind::Cycle`) moves the highlight
(`SUGGEST_PICK`, wrapping) when the card has 2+ words, and re-arms the card for itself, so a Tab
right after it takes the highlighted word; with one word, or no card, it passes. A Ctrl down while
the card is armed takes it down (`Kind::Dismiss`; the key passes: a tap of Ctrl is the safe "no").
The UX was chosen with a design review (Fable, 2026-12-06): no arrows by default (caret and
selection) and no Alt+digits (app shortcuts).

The keys are settings (Settings › Suggestions, `TakeKey`, `CycleKeys`, passed to the hook by
`hook::set_suggest_keys`; `hook::bubble_key` maps a key to Take / Next / Prev, tested): the word
is taken by Tab (default), → or either (→ for forms where Tab moves to the next field); another
word is chosen by Shift+Tab (default, next only), Shift+← → or Shift+↑ ↓ (both ways), or not at
all. Whatever the choice, the keys are swallowed only while the card is armed for the very last
key; any other time they reach the app.

Tab (`hook::Kind::Accept`, with a hold like a correction): `Machine::accept_suggestion` checks
the highlighted word still fits what is typed, types the rest of it and a space (Backspaces first when the
casing differs: `pa` -> `Paris`), and the field model follows. The take arms the hook for the next
boundary key (`hook::arm_after_take`): punctuation typed right after it takes the place of the
space (`Action::Retype`: `school .` -> `school.`), for . , ) ] } … always and for ; : ! ? only when
the text is not French (French typography keeps that space; `Engine::p_french`). When it no longer fits, the Tab is
sent on. A click, any other key, a focus change or 4 s idle take the card down. The hint on the card says
the chosen keys: "Tab · Shift+Tab next", "→ · Shift+↑ ↓" (just the take key for one word).

Learning (`Learn::Phrase`): the machine hands finished text to `Engine::learn_phrases`: a
sentence once the next word starts (a Backspace over the period cancels it), a chat line when
Enter sends it, the text of a field when the focus leaves it. A click or a navigation key
mid-sentence learns nothing (the caret may be going back to fix it). Incognito, code and
password fields learn nothing. Saved to `phrases.dat` with the learned data; "Forget
everything" clears it.
