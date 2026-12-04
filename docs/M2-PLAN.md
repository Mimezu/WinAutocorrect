# M2 plan: the resident app

M2 turns the M1 engine into the always-running tray app (SPEC §13): hook, engine thread, injector, context thread, tray, autostart, toggle hotkey, per-app rules, Backspace undo, revert learning, word lists, the core settings pages, and the first-run WoW name import (SPEC §5, "M1 result").

**Done when (code side):** the app builds with zero clippy warnings, every pure part is unit-tested, a headless replay test drives the whole keystroke path with a fake injector, and the docs say how to run it. The user's week of daily use comes after; nothing is launched on the desktop during M2.

## Hard rules while building

- **Nothing on the desktop.** Never run `WinAutocorrect.exe`, never install a hook, never call `SendInput`, never open a window, never take focus. The user is playing. Tests that need Windows input are `#[ignore]` with a note.
- **Low priority.** Every cargo run goes through `cmd /c start "" /low /b /wait cargo …` (child rustc processes inherit the priority class). `~/.cargo/config.toml` already caps jobs at 4.
- **Read-only reference code.** Mosaic (`H:\MKOProjects\Mosaic\v3`), WowHelper (`C:\games\WowHelper`), the spikes. Copy files into the new crate; never edit them in place.
- **WoW files are read-only**, and their content never leaves the PC.
- The engine crate's public API stays as it is. If the app needs something new from it, add it without changing existing behaviour, and the M1 eval must still meet every target (`eval` with and without `--no-lang-prior`).

## Crate

`crates/app`, package `winautocorrect`, lib `winautocorrect` + bin `WinAutocorrect` (05 §3.3 skeleton, minus the BridgeControl, clipboard, DirectComposition and IME features until M4/M5). Edition 2024, workspace lints, Mosaic's profiles (already in the root `Cargo.toml`). Add it to the workspace members.

Pure modules first, `#[cfg(windows)]` layers after (WowHelper's split, 05 §2.15). Module headers in the house style: what it does, the rules, "Pure parts (tested): …", "Doc: …".

```
crates/app/src/
  main.rs        flags: --tray (start hidden), --quit, --toggle, --settings; single instance; run
  lib.rs
  -- pure (tested anywhere) --
  typing.rs      THE keystroke state machine: decoded keys in, actions out (see below)
  apps.rs        per-app rules: matching (product name → exe → class, optional title), modes, defaults
  settings.rs    serde Settings, #[serde(default)], data_dir(), atomic_write, writer thread
  store.rs       words.txt (user list, plain text) and learned.dat (DPAPI) load/save, debounced
  wownames.rs    names from WoW SavedVariables .lua text (pure parser + filter)
  stats.rs       counters for the Advanced page (hook time avg/max, queue depth, corrections, undos)
  -- windows --
  sys/hook.rs    WH_KEYBOARD_LL + WH_MOUSE_LL (button-down only) on one above-normal thread
  sys/layout.rs  dead-key table learned per HKL, composer (spike decode.rs)
  sys/inject.rs  SendInput builders (spike inject.rs)
  sys/context.rs the context thread: foreground/focus events, process identity, UIA tier + password
  sys/uia.rs     cached UIA queries (spike context/uia.rs), text-before-caret verify
  sys/hotkey.rs  Mosaic's, as is
  sys/autostart.rs  HKCU Run key
  sys/single.rs  WowHelper's single instance (+ --quit, --toggle)
  sys/secret.rs  Mosaic's DPAPI
  sys/diag.rs    Mosaic's hang watchdog (optional in M2)
  log.rs         WowHelper's logger (never logs typed text)
  core.rs        the engine thread: owns Engine, typing::Machine, the injector, learning saves
  tray.rs        WowHelper's tray, adapted (states, menu, TaskbarCreated, no timer)
  icon.rs        tray icons drawn in code
  ui/            (second step) winit + egui + D3D11 painter, theme, settings window, toasts
```

## The keystroke path

Proven in M0 (`spikes/keys`); keep its numbers and rules (SPEC §4.2, §4.3, M0-keys.md).

1. **Hook thread** (above-normal priority, nothing else on it). The callback: ignore our own marked events; track modifiers; while a correction is in flight, hold real keys; a key with Ctrl / left Alt / Win is a `Shortcut` (passes, resets the word); `ToUnicodeEx` with flag `0x4` and the foreground thread's HKL; push a small `Ev` to the engine; return. It swallows only: (a) the boundary key right after an **armed** word, (b) Backspace while undo is armed, (c) held keys. Target < 50 µs, measured into `stats`.
2. **Engine thread** runs `typing::Machine` over the events. After each letter it calls `Engine::on_letter`; if the prepared decision is a `Replace`, it arms the hook with the letter's sequence number. The hook swallows the boundary only if it is the very next decoded key after that letter, so if the engine ever falls behind, the word simply isn't corrected (fail-safe).
3. **Correction**: one `SendInput` with Backspace × (differing tail) + the new tail as `KEYEVENTF_UNICODE` + the boundary key replayed as its real vk/scan (so Enter still sends, `.` still types). **Hold spans the whole SendInput call**, abort at 40 ms (M0-keys §3.1: early release scrambles bursts). The replayed boundary carries its own marker so the machine doesn't count it twice.
4. **Backspace undo**: if the very next key after a correction (within 5 s) is Backspace, restore exactly what was typed plus the boundary, call `Engine::on_revert`, and show the learned toast when the outcome says it became permanent.
5. **Retype revert**: the corrected word deleted with Backspace and the original retyped at the same spot also counts as a revert (SPEC §6.1).
6. **Learning calls**: `on_correction` once the next word starts with no undo; `on_word_typed` for each word left alone (with `TypingStats` from the machine); `on_session_start` once per app start. Saves are debounced to the writer thread. **Incognito**: corrections still happen, nothing is learned or saved.
7. **Word model resets** on: focus change, mouse button down, navigation keys (arrows, Home/End, PgUp/PgDn, Tab, Esc, Delete), shortcuts, IME composition, layout change.

`typing.rs` is pure: it takes `KeyIn { seq, t_ms, kind, text/vk }` events and returns `Action`s (`Arm(seq)`, `Disarm`, `Correct { backspaces, insert, boundary }`, `Undo { … }`, `Learn(…)`). The engine thread turns actions into SendInput and engine calls. All the cases above are unit tests, plus a **replay test** that types whole sentences with dead keys, held keys, Backspace undo and retype reverts through `Machine` + the real `Engine` + a fake injector that applies the edits to a `String`, and checks the final text.

`before` text: the machine keeps the last ~300 characters typed in the current field (in memory only, cleared on focus change). In a Tier 1 field the context thread also reads up to 200 characters before the caret via UIA, started at the last letter, off the key path. If that read is back by the boundary and doesn't end with the word the machine thinks it's correcting, no correction (the field changed under us). If it isn't back, Tier 1 still corrects using the machine's own text (the M0 numbers say UIA is 0.2–3.6 ms warm, so this rarely happens); log the count.

## Context thread

COM MTA thread. `SetWinEventHook` (out of context) for `EVENT_SYSTEM_FOREGROUND` and `EVENT_OBJECT_FOCUS`. On each change it publishes a `Snapshot { app_key, product, exe, class, tier, field: FieldKind, password, mode }` that the engine thread reads (an `Arc` swap or a mutex the engine only `try_lock`s).

- **Process identity first:** product name from the exe's version resource, else exe name, else window class (SPEC §9: Battle.net renames its exe).
- **Games are decided by process before any UIA call** (M0-context: WoW stalls UIA 50–270 ms). A game in front with the "off" rule → **the hook is uninstalled** until the game leaves the front. Zero cost while playing.
- UIA tiers as in SPEC §4.1 with the M0 rules (ARIA role for Chromium, `readonly`, Documents only while focused, TextPattern2 missing, warm-up re-query once, never `GetVisibleRanges`).
- Password: `IsPassword` → field `Password` → nothing at all, not even the word buffer.
- Elevated windows: our hook can't inject there; detect (`OpenProcessToken` elevation of the foreground process vs ours) and treat as Off.

Window words (protection from visible text) belong to M3. M2 passes `window_words: None`.

## Per-app rules

`apps.rs`: rules match on product, exe, class, optional title substring; first match wins; modes Off / Correct (Predict/Both arrive with M5, keep the enum ready). Shipped defaults:

- Off: games (`Wow.exe`, `WowClassic.exe`, `Battle.net`, a short list of common launchers/games by exe), password managers (KeePass, KeePassXC, 1Password, Bitwarden), RDP/VMs (`mstsc.exe`, VMware, VirtualBox, Hyper-V `vmconnect.exe`), `LockApp.exe`, `consent.exe`.
- Off, one click to enable: terminals (`WindowsTerminal.exe`, `conhost.exe`, `cmd.exe`, `powershell.exe`, `pwsh.exe`, `wezterm-gui.exe`, `alacritty.exe`) and code editors (`Code.exe`, `devenv.exe`, JetBrains `*64.exe`, `sublime_text.exe`, `notepad++.exe`? no: Notepad++ is prose too, leave it on).
- Tray "Off in this app" adds a rule for the current app.

## Control

- **Tray** (WowHelper `tray.rs` adapted): icon states on / off / paused / incognito / problem; left click toggles, middle click pauses 1 h; menu: On/Off, Pause 15 min / 1 h / until tomorrow, Off in *app*, Incognito, Recent corrections (last 10, click = revert, in memory only), Settings, Open log, Quit. `TaskbarCreated` re-adds the icon. No timers: pause expiry is a one-shot `SetTimer` only while paused.
- **Toggle hotkey** Ctrl+Shift+Alt+K via Mosaic's `hotkey.rs` (a dedicated thread). A registration failure is shown in the tray tooltip and in settings, never silently.
- **Autostart**: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\WinAutocorrect = "<exe>" --tray`, rewritten at each start if the switch is on (the exe path may move).
- **Single instance**: a second start wakes the first (opens settings); `--quit` and `--toggle` reach the running one.
- **Health**: the hook measures its own time; if p99 goes over 1 ms for a minute, the app turns itself off and says so (SPEC §10 Advanced). A probe key (key-up of VK 0xE8, marked) every 30 s while typing detects a hook Windows removed, and reinstalls (M0-keys §5).

## Storage (`%LOCALAPPDATA%\WinAutocorrect\`)

- `settings.json`: plain JSON, nothing personal in it (Mosaic's store, no BOM, atomic writes).
- `words.txt`: the user's list (`word`, `Word!`, `typed => intended`), **plain text on purpose** so it can be edited by hand (SPEC §6.2). Reloaded when the file changes (checked on focus of the settings window and at most every 5 s while typing; no watcher thread).
- `learned.dat`: `Personal::learned_text()` encrypted with DPAPI (Mosaic `secret.rs`).
- `WinAutocorrect.log`: rotated, never contains typed text.
- Engine data: `data\` beside the exe, else `%LOCALAPPDATA%\WinAutocorrect\data`, else the repo's `data/build/bin` (dev). Missing data → tray state "problem" with the reason, the app stays harmless.

## First-run WoW name import

`wownames.rs` parses `.lua` SavedVariables text read-only from `C:\games\World of Warcraft\_forever_\WTF\Account\*\SavedVariables\*.lua` and `…\WTF\Account\*\*\*\SavedVariables\*.lua` (also `_retail_`, `_classic_`, `_classic_era_` if present). It keeps string literals and table keys that look like names: 3–16 letters (accents allowed), a capital first, not ALL-CAPS, not a lexicon word, seen in a name-like position (keys of tables, values next to `name`, `player`, `sender`, `author`, `realm`, `guild`, `character` fields) or seen ≥ 2 times. Realm-qualified `Name-Realm` gives both parts. The settings page shows the list with counts and checkboxes before anything is saved; saving adds them as `Source::Imported` with the group `WoW`, removable as a group. First run: a toast offers it; it is also a button on the Names & words page.

## Settings window (second step)

winit + egui 0.36 + WowHelper's D3D11 painter (`W/src/ui/gfx.rs`, shaders compiled in `build.rs` as Mosaic does), Mosaic's settings design (05 §1.1–1.7): sidebar, search, cards, reset dots, live apply, toasts, 0 frames idle, dark title bar, DPI handling. Opened from the tray; the window is destroyed when closed (no idle cost).

M2 pages: **General** (on/off, start with Windows, tray click, incognito, pause), **Correction** (typos, accents, capitals, sentence capitals, revert count 1–5, cross-language accents, UIA verify), **Languages** (English variant, French on/off, layout hint), **Names & words** (the user list editor, learned words list with source/count/delete, WoW import), **Apps** (rules table, add from the running apps, the defaults), **Shortcuts** (toggle; translate shows "arrives in M4"), **Privacy & data** (incognito, open data folder, forget everything learned, export), **Advanced** (live health: hook time avg/max, queue depth, corrections/undos today, memory; the auto-off threshold).

**Built (step 2), with these deviations** (docs/APP.md §10):

- The window is a top-level window on its own `ui` thread, not a modal over an app window (there is no app window): the sidebar and the content fill the client area, the OS resizes it, the size is remembered (not the position).
- Incognito is one row, on Privacy & data (labels are the rows' ids and must be unique; the tray menu has it too; the search finds it from "general").
- The Languages options are shown with the note "Takes effect in a later version" rather than left out, so what is stored is visible.
- "Corrections / undos today" are "since start" (the counters live in the process).
- The data download has no separate "Check" button: "Download / check" fetches only what differs, which is the check.
- Mosaic's `keep_rect_on_dpi_change` was copied without its maximize-cap part (it depends on Mosaic's `window_geometry`).
- The WoW import's first-run offer is a tray balloon at start (flag set then) and, when the window opens with the flag still unset, a toast with a clickable "Import".
- `--settings-only [PAGE]` opens the window alone (no hook, tray, hotkey or context thread) for visual checks.
- The theme's contrast test keeps TEXT2 and MUTED at 4.5:1 on their surfaces; Mosaic's TEXT3 is a hint tone (2.4–3.2:1) and is held to "visible", not AA.

**WoW link (added after step 2; docs/APP.md §11, docs/WOW-LINK.md), deviations from research/M2-wow.md:**

- The strip is read once per armed correction (35 ms after the letter), not at every letter typed: one grab per word that would change, none while nothing would.
- The field's length is checked only when the model knows it (after Enter emptied the chat box, or an empty field at focus); after a click or a navigation key the token hash alone decides. An answer that is not back when the boundary arrives counts as "no link" (strict, unlike tier 1's lenient late rule).
- In link mode nothing is learned from words merely typed (`Learn::WordTyped`): with the chat closed the letters are movement. Corrections and reverts still teach.
- "Correct via link" is one choice on the Apps page that sets a `Link` rule for each of the four game exes at once (kind Game), rather than a mode on the default rule.
- The process is made per-monitor DPI aware at start (`wowcap::dpi_aware`), as WowHelper does, so the grab's coordinates are physical pixels; winit asked for the same context later anyway.

## Order of work

1. Core (one agent): crate, pure modules with tests, sys layers, engine thread, context thread, tray (with menu, no settings window yet: "Settings" opens the folder), hotkey, autostart, single instance, storage. Headless replay test. Docs: `docs/APP.md`.
2. UI (a second agent, after 1): painter, theme, settings window and pages, toasts, WoW import page.
3. Me: review, run every test and the M1 eval, update SPEC, hand-on checklist for the user (first launch, typing in Notepad/Discord/Chrome, WoW untouched).
