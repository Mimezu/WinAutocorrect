# 01 · Windows input/output plumbing for a system-wide autocorrect

Research note, 2026-12-03. Target: Windows 10 Home 22H2 (19045), Rust 1.99, `windows` 0.62.

This note answers five questions: (1) how to see what the user types in every app, (2) how to know the user is typing text and not using shortcuts or playing, (3) how to replace text without lag or glitches, (4) how to draw ghost text at the caret, (5) how to read the text around the caret for context. It ends with a recommended architecture, a per-keystroke latency budget, the conflict-avoidance rules and the risks ranked.

Anything marked **untested** is a plan or a reading of the docs, not something I ran. Anything marked **from memory** was not confirmed by a source during this research and should be checked before it is relied on.

---

## 0. The short version

- **Use a low-level keyboard hook (`WH_KEYBOARD_LL`) as the only keystroke source, and `SendInput` with `KEYEVENTF_UNICODE` as the main way to replace text.** This is the only path that works in *every* window (Win32, Chromium, Electron, Office, games) and the only one that can *swallow* a key, which the accept gesture needs. Raw Input (what Espanso uses) sees keys but cannot block them. A TSF text service gives perfect context but only in TSF-aware apps, loads a DLL into every process, needs 32- and 64-bit builds and admin registration, and shows up as an input method the user must switch to. Not for v1.
- **Use UI Automation (UIA) on a separate worker thread as the source of truth**: is the focused element a text field, is it a password field, what text is around the caret, where is the caret on screen, and (after an injection) did the text end up as we intended. UIA is cross-process and costs milliseconds per call, so it never sits on the keystroke path. Chrome/Edge/Electron turn their accessibility tree on automatically when a UIA client asks, and since Chrome 138 they expose native UIA by default.
- **Tier the behaviour by what the focused app can tell us.** Full mode when UIA gives a TextPattern. Blind mode (current-word only, no context) when UIA sees an editable control but no text. A per-app opt-in profile for games (WoW chat). Off when the field is unknown, a password, elevated, remote desktop, or a terminal/code editor.
- **The hook callback must do near-zero work** (read the struct, check flags, push to a channel, return). Windows removes a hook silently after it has been slow too often (300 ms default, up to 1000 ms max per call; ~10 strikes). Nothing cross-process or blocking in the hook. Ever.
- **The hard parts are not the APIs; they are the state model and dead keys.** The hook sees virtual keys and scan codes, not characters. Turning them into text on a French AZERTY layout with dead keys (`^`+`e` → `ê`) and AltGr means calling `ToUnicodeEx` with the undocumented-but-documented bit `0x4` ("keyboard state is not changed", Windows 10 1607+) and composing dead keys ourselves. And every click, arrow, paste or focus change must reset the "current word" model, which should then be re-read from UIA before any correction is injected.

---

## 1. What the user's own code already proves

Read before this note; this is the baseline we can reuse.

**Mosaic `src/sys/kbhook.rs`** (`H:\MKOProjects\Mosaic\v3\src\sys\kbhook.rs`)
- A `WH_KEYBOARD_LL` hook on its **own thread with a bare `GetMessageW` loop**. The comment is exactly right: "Windows waits for the hook's thread on every keystroke system-wide, so it must never share the busy UI thread."
- Ignores injected keys (`LLKHF_INJECTED`), ignores keys with Ctrl/Alt/Win held (`GetAsyncKeyState`), and detects "the app with the keyboard is in a text field" with `GetGUIThreadInfo(tid).hwndCaret` on the foreground window's thread. That caret check is the cheapest "is the user typing" signal and it is reused below as the first rung of the detection ladder. Its limit: it only works for apps that use the Win32 system caret (Chromium does, but only once accessibility is on; WoW never does).
- Swallows the key-down and remembers to swallow the matching key-up (`SWALLOW_UP`). The accept gesture needs the same pattern.

**Mosaic `src/sys/hotkey.rs`**
- `RegisterHotKey` on a dedicated thread with `MOD_NOREPEAT`; registrations that fail report "already used by another app". It refuses a global shortcut with no modifier (except F-keys and Pause) because "a global shortcut without a modifier would swallow that key in every app". Good rule; keep it.
- Mouse-button hotkeys through a `WH_MOUSE_LL` hook with `GetAsyncKeyState` for modifiers.

**WowHelper `src/voice.rs` and `src/gesture_io.rs`** (`C:\games\WowHelper\src\`)
- A second LL hook that takes Shift+Enter / Ctrl+Enter only when WoW is in front (`wow_in_front()` compares `GetForegroundWindow()` with the known WoW windows), and swallows the auto-repeat and the release of a key it took.
- Text goes into WoW's chat box through a **clipboard paste handshake** (`Ctrl+Shift+F10` opens the box through the addon, `clip::set`, `Ctrl+V`, restore the saved clipboard). Chords are `SendInput` scan-free `KEYBDINPUT{wVk}` arrays, pressed in order and released in reverse, with a 30 ms hold (`CHORD_MS`). It waits for the user's modifiers to be up before sending (`keys::wait_up`). This proves `SendInput` virtual keys reach the WoW chat box. It does **not** prove that `KEYEVENTF_UNICODE` (VK_PACKET) text reaches it; that is an experiment to run (section 2.6).

**WowHelper `src/tray.rs`**: a plain `Shell_NotifyIconW` tray on the window thread with a popup menu, plus a single-instance mutex. Reusable as is.

---

## 2. Option A: `WH_KEYBOARD_LL` hook + `SendInput`

### 2.1 How the hook behaves and the timeout rule

- The hook procedure runs **in the context of the thread that installed it**; Windows sends it a message and **waits** for the callback before the keystroke continues to the foreground app. This is why the hook thread must be dedicated and idle.
- **Timeout:** the callback must return within `LowLevelHooksTimeout` (`HKCU\Control Panel\Desktop`, milliseconds; default 300 ms). On Windows 10 1709 and later the maximum is 1000 ms; bigger values are clamped to 1000. The docs say that if the hook times out, the message is passed to the next hook; and that on Windows 7 and later "the hook is silently removed without being called. There is no way for the application to know whether the hook is removed." Source: [LowLevelKeyboardProc](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc). A Microsoft support blog described the Win7 rule in detail: an application may time out 10 times; on the 11th Windows unhooks it, by design ([Global hooks getting lost on Windows 7](https://learn.microsoft.com/en-nz/archive/blogs/alejacma/global-hooks-getting-lost-on-windows-7)). I did not find a Windows 10 statement of the strike count; treat "about ten slow callbacks, ever, and you are gone" as the rule.
- A slow callback also means the **whole system's typing lags** for that duration, in every app. This is the single most important engineering constraint.

**Consequences for the design**
- The hook thread runs nothing but `GetMessageW` and the callback. The callback: read `KBDLLHOOKSTRUCT`, check `flags` and `dwExtraInfo`, read a few atomics (mode, "suggestion shown", "holding keys"), optionally call `ToUnicodeEx` with the no-state-change bit (microseconds, local), push a small struct to a lock-free channel (e.g. `crossbeam_channel` bounded, `try_send`), return. Target: under 50 µs; hard ceiling: under 1 ms. No `GetForegroundWindow`, no `GetGUIThreadInfo`, no COM, no allocation that can block, no logging to disk, no mutex that any other thread holds for long.
- The hook thread should be set to a high priority (`THREAD_PRIORITY_TIME_CRITICAL` is common for hooks; `ABOVE_NORMAL` is enough) so a busy engine thread never starves it.
- **Detecting a lost hook:** the OS gives no signal. Two options, both **untested**: (a) a periodic health probe: inject a harmless key-up for an unassigned virtual key (e.g. `0xE8`) with our `dwExtraInfo` marker every 30 s and check the hook saw it; if not, re-install; (b) simply re-install the hook every N minutes (Unhook + SetWindowsHookEx; cheap, and re-installing moves us to the front of the hook chain, which is also where we want to be, after e.g. AutoHotkey). Measure the callback duration in debug builds and log the max; the probe is the only runtime check.
- Alternative source, **Raw Input** (`RegisterRawInputDevices` with `RIDEV_INPUTSINK` on a hidden window): it has no timeout and cannot be removed, but it **cannot block or modify a key**. Espanso uses exactly this (section 6). We need blocking for the accept gesture and for "hold the user's keys while a correction is injected", so Raw Input alone is not enough. It could serve as a watchdog for the hook (if Raw Input sees a key the hook did not, the hook is gone). Note the Wine test reports that `KEYEVENTF_UNICODE` input produces no `WM_INPUT` in some configurations; Raw Input is not a reliable mirror of injected text ([wine-gitlab thread](https://list.winehq.org/archives/list/wine-gitlab@list.winehq.org/message/7JMALYIKSXWGD6O6IZPNZXO4NJON3TNM)).

### 2.2 From virtual keys to characters (AZERTY, dead keys, AltGr, IME)

The hook sees `vkCode`, `scanCode`, `flags` (extended, injected, Alt down, key up). It never sees the character. The app computes the character later with `TranslateMessage`, using its own thread's keyboard layout and the kernel's dead-key state.

- **`ToUnicodeEx` has a side effect.** The docs: "As ToUnicodeEx translates the virtual-key code, it also changes the state of the kernel-mode keyboard buffer. This state-change affects dead keys, ligatures, Alt+Numeric keypad key entry, and so on." Calling it from a hook is known to **destroy the pending dead key** in the target app (press `^`, then `e`, get nothing). Source: [ToUnicodeEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-tounicodeex); the Firefox bug on this: [bug 880971](https://bugzilla.mozilla.org/show_bug.cgi?id=880971).
- **The fix is bit 2 of `wFlags`:** "If bit 2 is set, keyboard state is not changed (Windows 10, version 1607 and newer)". Same doc page. Espanso's Windows detector passes `1 << 2 | 1` for this reason ("needed to avoid changing the keyboard state for some layouts"), see section 6. The user is on 22H2, so this is available.
- **With bit 2 the function will not compose dead keys for us.** The pending dead key lives in the kernel buffer we are not allowed to touch. So: when `ToUnicodeEx` returns `< 0`, the key is a dead key; it writes the spacing form (e.g. `´` U+00B4, `^`, `¨`, `` ` ``, `~`) in the buffer. Remember it. On the next key, take the base character and **compose it ourselves**: map the spacing accent to its combining mark (U+0301, U+0302, U+0308, U+0300, U+0303, plus `¸` → U+0327 and `˚` → U+030A) and run Unicode NFC (crate `unicode-normalization`). If NFC does not produce a single character, the layout would have emitted the accent then the letter; model it that way. **Untested**, but it is exactly what the layout does and it keeps the hook read-only.
- **Key state for `ToUnicodeEx`:** `GetKeyboardState` in the hook thread returns *our* thread's state, which is stale. Build the 256-byte array from `GetAsyncKeyState` for Shift, Control, Menu (Alt), Caps Lock toggle, and the left/right variants. **AltGr on AZERTY** arrives as `VK_RMENU` plus a synthetic `VK_LCONTROL` (Windows fakes a left-Ctrl down for AltGr). Treat Ctrl+Alt pressed with `VK_RMENU` as AltGr (text), and *left* Alt + Ctrl as a shortcut (not text). Espanso's comment on the same problem: it clears the buffer "when Alt is held without Ctrl", preserving AltGr. The layout to pass is the **foreground thread's** layout: `GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow()))`. That is two cross-process-ish calls; do them on the context thread on focus change and cache the `HKL` in an atomic for the hook. Windows also broadcasts `WM_INPUTLANGCHANGE` to the focused window only, so re-read the layout on every focus change and after `VK_LWIN`+Space / Alt+Shift combos.
- **IME (CJK) composition:** when an IME is composing, the LL hook still sees raw keys but the app receives `VK_PROCESSKEY`; our text model would be garbage. Query the foreground thread's IME state from the context thread: `ImmGetDefaultIMEWnd(hwndFocus)` then `SendMessageTimeout(imeWnd, WM_IME_CONTROL, IMC_GETOPENSTATUS, 0)`; nonzero means the IME is open ([IMC_GETOPENSTATUS](https://learn.microsoft.com/en-us/previous-versions/windows/embedded/ms905960(v=msdn.10)), [ImmGetDefaultIMEWnd](https://learn.microsoft.com/en-us/windows/win32/api/imm/nf-imm-immgetdefaultimewnd)). Cross-process use of this message is **untested** here, but the default IME window exists per thread and the message is designed for it. Simpler rule for this user: if the active layout is a CJK one, the engine is off.
- **Key repeat:** the LL hook gets repeated `WM_KEYDOWN` events with no repeat flag. Treat them as typed characters for the text model; ignore repeats for gestures/hotkeys (a key already down cannot "tap").

### 2.3 Telling injected keys from real ones

- `KBDLLHOOKSTRUCT.flags & LLKHF_INJECTED` is set for all `SendInput`/`keybd_event` input; `LLKHF_LOWER_IL_INJECTED` for input from a lower integrity level. Any process can set these implicitly, so they identify "injected" but not "injected by us". Other injectors on this machine today: WowHelper (chords and Ctrl+V), the DualSense gesture layer, AutoHotkey if any.
- Put a **magic value in `dwExtraInfo`** on every `INPUT` we send (Espanso leaves it at 0; we should not). The hook then has three classes: ours (ignore for the text model, but use to confirm delivery), other injected (treat like typed text, since it will become text in the app; e.g. WowHelper's paste), real.
- **`KEYEVENTF_UNICODE` events show up in the hook as `vkCode = VK_PACKET (0xE7)` with the character in `scanCode`.** That is handy: the hook can confirm our injected text passed through.

### 2.4 Replacing text: `KEYEVENTF_UNICODE`, scan codes, clipboard

Three ways to put text into the focused control from outside the process:

1. **`SendInput` with `KEYEVENTF_UNICODE`** (one down + one up per UTF-16 unit, `wVk = 0`, `wScan = char`). The system synthesizes `VK_PACKET`, the app gets `WM_KEYDOWN(VK_PACKET)` and `TranslateMessage` turns it into `WM_CHAR` with our character ([KEYBDINPUT](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-keybdinput), [SendInput](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-sendinput)). Independent of the keyboard layout, handles accents, supports surrogate pairs. Works in Win32 edit controls, RichEdit, WPF, UWP/WinUI, Chromium/Electron, Firefox, Office, Qt. **Does not work** in apps that read Raw Input or DirectInput only (games), or that map scan codes themselves. Espanso, PhraseExpress ("simulating individual keystrokes") and AutoHotkey's `SendInput {Text}` mode all rely on this.
2. **`SendInput` with virtual keys / scan codes** (what WowHelper does for chords). Layout-dependent; needs `VkKeyScanExW` to find the key + shift state for each character in the *foreground* layout; characters not on the layout cannot be typed this way. Use only for control keys (Backspace, arrows, Enter) and as a fallback for games.
3. **Clipboard + Ctrl+V** (what WowHelper does for whole lines; PhraseExpress uses it for long/formatted text). Reliable in nearly everything, including WoW, but it touches the clipboard (section 7) and some apps paste with formatting. Use for long replacements (the translate hotkey) and for game profiles.

**Atomicity.** The `SendInput` docs: events in one call are inserted "serially into the keyboard or mouse input stream. These events are not interspersed with other keyboard or mouse input events inserted either by the user ... or by calls to keybd_event, mouse_event, or other calls to SendInput." So one `SendInput` call with `[Backspace×n, chars…, trailing space]` is a single block relative to the user's keys. This is why a correction should always be **one `SendInput` call**, never a loop with sleeps (the `*_with_delay` variants in Espanso exist for apps that drop fast input; keep that as a per-app option, default off).

**Modifiers held by the user.** If Shift is physically down when we send Backspace, the app sees Shift+Backspace (harmless in most, but Ctrl+Backspace deletes a word, Alt+Backspace is undo in some editors). Rules: never inject while Ctrl, Alt or Win is down (defer until released; `GetAsyncKeyState` poll or wait for the hook's key-up); Shift down is tolerable for Unicode packets (the character is fixed) but not for Backspace, so release Shift around the Backspaces with a `KEYEVENTF_KEYUP` for `VK_LSHIFT/VK_RSHIFT`... **no**: faking a Shift release confuses the app's modifier tracking (sticky-modifier bugs are the classic symptom in Blender, reWASD and kanata reports). Better: **wait**. The user has just typed a space; Shift is rarely down; if it is, wait up to ~150 ms for it to lift, then inject, else cancel the correction. WowHelper's `keys::wait_up` is this.

**UIPI.** `SendInput` "is subject to UIPI. Applications are permitted to inject input only into applications that are at an equal or lesser integrity level" and when blocked "neither GetLastError nor the return value will indicate the failure" ([SendInput](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-sendinput)). Elevated windows are covered in section 7.

### 2.5 Races: the user keeps typing while we inject

The correction fires on a boundary key (space, punctuation, Enter). Between the hook seeing that key and our `SendInput`, the user can type more. If we let the boundary key through and then send Backspaces, a fast next letter can land *before* our Backspaces and be eaten. AutoHotkey users describe exactly this interleaving ("the keys may become interspersed") and fix it by buffering input while sending ([Buffered hotstrings thread](https://www.autohotkey.com/boards/viewtopic.php?p=565359)).

Plan (**untested** as a whole, each piece is standard):

1. Hook sees the boundary key (real, no Ctrl/Alt/Win). The engine has already decided, from the previous letters, that the current word will be corrected if a boundary comes (the decision is precomputed on every letter, so at the boundary there is nothing to compute).
2. Hook **swallows** the boundary key-down, sets `HOLDING = true`, posts "boundary: vk X" to the engine.
3. While `HOLDING`, the hook swallows every further real key event and appends it to a small ring buffer (down and up, with vk, scan, flags). Hard cap: if holding lasts more than ~40 ms, stop swallowing and give up on the correction (the engine must also abort cleanly).
4. Engine (already awake) sends **one** `SendInput`: `Backspace × len(word)`, the corrected word as Unicode packets, the boundary character (as a Unicode packet, or the original vk for Enter/Tab), then `HOLDING = false`, then **re-plays the ring buffer** through `SendInput` with our marker (as Unicode packets if we decoded them to characters, else as vk/scan).
5. The replayed keys show up in the hook with our marker and are fed to the text model as typed text.

Typical hold time: well under 5 ms (engine wake-up + one `SendInput`). The user sees the word change right as the space appears. Apps that process input slowly (Electron) will show a brief flicker of the old word; nothing we can do from outside, and the TSF route (section 4) is the only way to avoid it.

**Undo:** if the very next real key after a correction is Backspace, undo our correction (Backspace × len(new word)+1, retype the original word and boundary) and count it as a revert for the learning rule. This is the iPhone behaviour users expect, and the "revert the same correction a few times and it stops" rule falls out of it.

### 2.6 Games and the WoW chat box

- WoW's chat box is a DirectX-drawn edit box: no system caret, no UIA, no `WM_GETOBJECT`. The hook still sees the keys. The two problems are **knowing the box is open** and **injecting**.
- **Is the chat open?** Options, in order of reliability: (a) the user's own addon (the RPVoice/MimezuChat addons already talk to WowHelper through a strip on screen and a key protocol): an addon can draw a tiny marker pixel or a strip value when `ChatFrame1EditBox` has focus (`EditBox:HasFocus()`), and the helper reads it as it already reads the strip. This is the WowHelper way and it is exact. (b) Track Enter / `/` / Escape in the hook as a state machine (Enter opens the box, Enter or Escape closes it) – fragile (keybinds, clicks on chat, `/r`). (c) Screen heuristics. Go with (a); it is already proven infrastructure in this user's setup. Note the WoW API also exposes `EditBox:IsInIMECompositionMode()`, so the game has IME awareness ([warcraft.wiki.gg](https://warcraft.wiki.gg/wiki/API:EditBox_IsInIMECompositionMode)); whether that means a Windows IME context is opened while the box has focus (which `IMC_GETOPENSTATUS` could see from outside) is **unknown**; test it.
- **Injecting into WoW:** WowHelper proves vk chords and clipboard paste work. Whether `KEYEVENTF_UNICODE` text is accepted by WoW's edit box is **untested**; many games use Raw Input or DirectInput and ignore `VK_PACKET`. Experiment first. If it fails: per-app profile that uses `VkKeyScanExW` scan-code typing for ASCII and the clipboard for anything else, or simply select-all + paste the whole corrected line (WoW supports Ctrl+A? The addon handshake uses "put the line back selected", so selection-then-paste is already a known-good path).
- **Game keybinds when not typing:** when the game profile says "chat closed", the hook must be a pure pass-through: no decoding, no model, no gestures. The on/off and translate hotkeys should also be disabled or must not collide with the game's keybinds (section 8.4).

### 2.7 Keeping a reliable "current word" model

The hook-only model is a stack of characters for the word being typed plus the previous boundary. It is right only if nothing moved the caret behind our back. Reset (empty) the model on:
- any navigation or editing key: arrows, Home/End, PgUp/PgDn, Tab, Enter, Escape, Delete, Insert;
- any key with Ctrl, Alt or Win (shortcuts, paste, undo, Ctrl+Backspace);
- any mouse button down anywhere (needs a `WH_MOUSE_LL` hook that only looks at button-down events, like Mosaic's `mouse_proc`; AutoHotkey's hotstring recognizer also resets on mouse clicks unless `NoMouse` is set, see [Hotstrings](https://www.autohotkey.com/docs/v2/Hotstrings.htm));
- focus change or foreground change (`EVENT_OBJECT_FOCUS`, `EVENT_SYSTEM_FOREGROUND` via `SetWinEventHook`, or UIA focus events; section 3.3);
- keyboard layout change;
- more than ~2 s of idle (the user may have used the mouse to select text: a new word can start in the middle of an old one).

Backspace pops one character (if the model is empty, it stays empty: we do not know what was deleted).

**Before injecting, verify with UIA (Tier 1 only):** read the text just before the caret (`TextPattern2::GetCaretRange`, expand backwards one word) and check it equals the model's word. If it differs, do nothing and resync the model from UIA. This single rule removes most "wrong text destroyed" failures. It costs one UIA round trip (a few ms) and happens *after* the boundary key, so it can be off the hot path: start the read when the word's last letter is typed (speculatively), and only block the correction on it, never the keystroke.

---

## 3. "Is the user typing into a text field right now?"

A ladder from cheapest to most exact. Every rung runs on the **context thread**, never in the hook. Results are published as atomics/snapshot for the hook and engine.

### 3.1 `GUITHREADINFO.hwndCaret` (Mosaic's trick)
`GetGUIThreadInfo(foregroundThreadId)`: `hwndCaret` non-null and `rcCaret` give the window and the caret rectangle (client coordinates of `hwndCaret`) for apps that use the Win32 system caret. Works for: classic Edit/RichEdit, Notepad, Word (yes), WPF (yes, it creates a system caret for accessibility), Firefox (it creates an invisible system caret for ATs, see [bug 1364544](https://bugzilla.mozilla.org/show_bug.cgi?id=1364544)), Chromium (**only** once accessibility is on; it then creates a native caret and answers `OBJID_CARET`, see Chromium's [`ax_system_caret_win.cc`](https://sources.debian.org/src/chromium/138.0.7204.183-1/ui/accessibility/platform/ax_system_caret_win.cc)). Fails for: games, many Qt/Java/custom-drawn apps, some Electron builds before a11y is on. Raymond Chen's recent post confirms the rule: the system caret query "only works for programs that use the system caret", and custom-caret apps are expected to answer `OBJID_CARET` ([Old New Thing, 2026-01-08](https://devblogs.microsoft.com/oldnewthing/20260108-00/?p=111973)). It is cheap (one call), so keep it as a fast pre-check and as the caret-rect fallback.

### 3.2 UIA focused element
`IUIAutomation::GetFocusedElement()` then: `ControlType` (Edit, Document, ComboBox with an Edit child), `IsKeyboardFocusable`, `IsEnabled`, `IsPassword` (`UIA_IsPasswordPropertyId`), the `ValuePattern`'s `IsReadOnly`, and whether `TextPattern` / `TextPattern2` is available. Use a **cache request** (`CreateCacheRequest`, add these properties and patterns) so one cross-process call returns everything. Decision:
- Edit/Document + not read-only + not password + TextPattern available → **Tier 1 (full)**.
- Edit-like + not password, no TextPattern (ValuePattern only, custom controls) → **Tier 2 (blind)**.
- Password → **off, hard**. Also check the classic `ES_PASSWORD` style via `GetWindowLongPtrW(hwndFocus, GWL_STYLE)` when the focused HWND is class `Edit`, as a second lock.
- Anything else (Button, List, Pane, Custom, unknown) → **off**, unless an app profile says otherwise (games).

Web pages: Chromium exposes `<input>` and `<textarea>` as Edit and `contenteditable` as Document/Group with TextPattern. Grammarly's own guidance says the same thing from the other side: a native text field must expose the UIA Text Pattern for Grammarly to work, and on the web it handles `textarea` and `contenteditable` ([Grammarly integration notes](https://help.superhuman.com/hc/en-us/articles/46242102540813-How-do-I-integrate-Grammarly-with-my-website-or-application)). That is strong evidence UIA TextPattern is the practical choice on Windows for a Grammarly-class product.

### 3.3 Focus change events (so we never poll)
- `SetWinEventHook(EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS, …, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)` plus `EVENT_SYSTEM_FOREGROUND`. Needs a message loop on the installing thread. Cheap and universal (Chromium fires it, Office fires it, games generally do not).
- Or `IUIAutomation::AddFocusChangedEventHandler` (UIA, richer: gives the element directly).
- On each focus event, run 3.1 and 3.2 once, classify, publish. Re-run on a timer only if the app does not fire focus events (games).

### 3.4 Chromium and Electron specifics
- **Accessibility is off until a client asks.** "Accessibility features in Chrome are off by default and enabled automatically on-demand" ([Chromium accessibility overview](https://chromium.googlesource.com/chromium/src/+/HEAD/docs/accessibility/overview.md)). The Windows detection trick: Chrome fires `NotifyWinEvent(EVENT_SYSTEM_ALERT, …, custom id 1)`; if it then receives `WM_GETOBJECT` for that id it assumes an AT is present ([Chromium accessibility design doc](https://chromium.org/developers/design-documents/accessibility)). Any UIA or `IAccessible` query from our process counts; the first call is slower (Chrome builds the tree), later ones are normal. There is no outside switch per process other than launching Chrome with `--force-renderer-accessibility` ([accessibility switches](https://sources.debian.org/src/chromium/139.0.7258.127-1/ui/accessibility/accessibility_switches.cc)), which we should not require of the user. Accessibility mode has a CPU/memory cost in Chrome; it is the same cost Grammarly and screen readers impose, and it is accepted practice.
- **Native UIA is on by default since Chrome 138** (gradual rollout from 126; the old MSAA-to-UIA proxy is gone; MSAA/IAccessible2 remain) ([Chrome developers blog, Aug 2025](https://developer.chrome.com/blog/windows-uia-support-update)). Edge follows. Electron apps (VS Code, Discord, Slack, Obsidian) follow whichever Chromium they bundle; expect a mix for a year or two; both UIA (via the proxy) and IAccessible2 work on older ones.
- A reported Grammarly gap: its popup did not appear in Obsidian for one user while it worked elsewhere ([Obsidian forum](https://forum.obsidian.md/t/inconsistent-popup-from-grammarly-desktop-app-on-windows/72797)). Expect per-app oddities; the tiering must degrade, not break.

### 3.5 Failing safe
- Default for unknown = off. Off means: the hook passes everything, the model is empty, no overlay, no gestures swallowed, hotkeys (modifier combos) still work.
- When classification is stale (focus event fired but UIA not yet answered), stay in the previous state only if the HWND is unchanged; otherwise off.
- Never auto-correct inside a word being edited in the middle (model reset rules) and never when the UIA verification (2.7) disagrees.
- Password: hard off at both the field level (UIA/ES_PASSWORD) and the app level (credential dialogs, `consent.exe`, browsers' password prompts are UIA-flagged).

---

## 4. Option B: a TSF text service (TIP)

### 4.1 What it gives
A Text Input Processor is how IMEs work. It is a COM in-proc server (DLL) that TSF loads **inside each application** when the user's current input profile is ours. It then gets `ITfThreadMgrEventSink::OnSetFocus` (exactly when a TSF document gets focus), `ITfKeyEventSink::OnKeyDown/OnTestKeyDown` (keys before the app, with the ability to eat them, per context), read/write access to the document text through `ITfEditSession` + `ITfRange`, compositions (provisional text the app shows inline, with display attributes such as underline, dotted ghost styling), and precise caret/selection geometry via `ITfContextView::GetTextExt`. Microsoft's Edge explainer lists what TSF-aware apps get from the OS: autocorrection, text suggestions, input scope (URL, name, address…) ([TSF1 explainer](https://microsoftedge.github.io/MSEdgeExplainers/TSF1/explainer.html)). Windows' own "text suggestions for hardware keyboard" (Settings → Typing, since 1803) is delivered through this stack, which is why it works only in TSF-aware apps ([Windows blog, 2019](https://blogs.windows.com/windowsexperience/2019/09/23/windows-10-tip-text-suggestions-expands-language-support/)).

### 4.2 Which apps are TSF-aware
- **Chromium/Edge/Electron:** Chromium has a TSF 1.0 text store (`ui/base/ime/win/tsf_text_store.cc`, `tsf_bridge.cc`) behind a feature `TSFImeSupport` that a snapshot of `ui_base_features.cc` shows enabled by default ([ui_base_features.cc snapshot](https://chromium.googlesource.com/chromium/src/+/1e10be1e17b2350ca194bcaaa5ea55378a597952/ui/base/ui_base_features.cc)); a March 2026 Intent-to-Ship on respecting `autocorrect="off"` through TSF confirms TSF is the live path in Chrome 148 ([blink-dev](https://groups.google.com/a/chromium.org/g/blink-dev/c/pIecMZqlWA8)). I could not fetch the current file to confirm the default today; **from memory** it has been on for years. Electron inherits it.
- **Firefox:** TSF on by default since Firefox 41 (`intl.tsf.enable`, with `intl.tsf.support_imm` for IMM-based IMEs; made a static pref later) ([bug 1037328](https://bugzilla.mozilla.org/show_bug.cgi?id=1037328), [gecko commit](https://source-hub.etos-pro.ru/mozilla/gecko-dev/commit/6facd41997580615ea87f9821b4e5d16ac26ebdb)).
- **Office (Word, Outlook), Notepad, WordPad, WPF, UWP/WinUI, Windows Terminal:** TSF-aware. Windows Terminal uses the WinRT `CoreTextEditContext` (TSF via WinRT) for IME; **from memory** it exposes only the composition, not the buffer, so a TIP there gets composition but little context (I could not fetch its source; verify).
- **Games, Qt apps without the TSF plugin, Java/Swing, GTK, custom-drawn apps:** not TSF-aware, or only through the IMM32 compatibility shim (which gives a TIP keys and composition but no document text).

### 4.3 What it costs
- **It is an input method the user must switch to.** A keyboard-category TIP registers a *profile* (text service + language + optional substitute keyboard layout) via `ITfInputProcessorProfileMgr::RegisterProfile`, and "a text service is only available when an application has the focus and the proper language is selected in the language bar" ([Text service basics](https://learn.microsoft.com/en-us/archive/blogs/tsfaware/text-service-basics), [registration](https://learn.microsoft.com/en-gb/windows/win32/tsf/text-service-registration)). It appears in the Win+Space list as e.g. "French (France) · WinAutocorrect". It can **coexist** with the normal layout by registering with the French layout as its substitute HKL, so typing is unchanged; but the user must pick our profile (per language: French and English both), and Win+Space switching or an app that forces a profile drops us. Microsoft's own suggestions are not a TIP the user selects; we cannot be that invisible.
- **Two DLLs.** "Installing only the 32-bit version of a text service on a 64-bit Windows platform is neither recommended nor supported"; a 64-bit app silently fails to load a 32-bit service ([64-bit platform considerations](https://learn.microsoft.com/en-gb/windows/win32/tsf/64-bit-platform-considerations)). Registration writes `HKLM\SOFTWARE\Microsoft\CTF\TIP` (admin).
- **Our code runs inside every app.** A panic or a slow edit session freezes or kills Word or Chrome. Rust across COM boundaries must catch unwinds at every entry point. Debugging is per-host. Antivirus/anti-cheat (games) may object to an unknown DLL being loaded.
- **Rust feasibility:** real but costly. `windows` 0.62 has the full `Win32::UI::TextServices` bindings and the `implement` macro for COM classes (`ITfTextInputProcessorEx_Impl`, `ITfKeyEventSink_Impl`, `ITfThreadMgrEventSink_Impl`, `ITfEditSession_Impl`…) ([windows-docs-rs TextServices](https://microsoft.github.io/windows-docs-rs/doc/windows/Win32/UI/TextServices/index.html), [ITfKeyEventSink_Impl](https://microsoft.github.io/windows-docs-rs/doc/windows/Win32/UI/TextServices/trait.ITfKeyEventSink_Impl.html)). You write a `cdylib` with `DllGetClassObject`/`DllCanUnloadNow`/`DllRegisterServer`, a class factory, and the sinks. I found **no complete Rust TIP to copy**; the `imekit` crate uses `SendInput`, not a TIP. The reference is Microsoft's C++ `Windows-classic-samples` TSF samples, as a Microsoft Q&A answer to a Rust developer points out ([Q&A](https://learn.microsoft.com/en-us/answers/questions/1180471/simple-example-of-using-tsf)). Estimate: weeks, with a long tail of per-app bugs. A Microsoft TSF engineer's warning: a service that wants to be "completely agnostic as to keyboard layouts" probably does not want `ITfKeyEventSink` ([tsfaware blog](https://learn.microsoft.com/it-it/archive/blogs/tsfaware/what-to-do-when-you-push-a-key)).

### 4.4 Verdict
Not for v1. The hook+UIA path covers every app, needs no admin, no DLL injection, no profile switching. A TIP would be a **v2 "quality" add-on for TSF apps** (flicker-free compositions in Word and Chrome, exact context, exact caret), layered on the same engine, and the hook would still be needed for everything else. One concrete lead if v2 happens: the `ITfFnSearchCandidateProvider` family is how a TIP feeds candidates to Windows' own suggestion UI (**from memory**; verify).

---

## 5. Reading context and the caret rectangle

### 5.1 UIA TextPattern / TextPattern2
- `IUIAutomationTextPattern2::GetCaretRange(&isActive)` gives a degenerate range at the caret. `ExpandToEnclosingUnit(TextUnit_Line/Paragraph)` and `Move(TextUnit_Word, -N)` give the words before it; `GetText(maxLength)` reads them; `GetBoundingRectangles()` gives screen rectangles (DIPs in screen coordinates). `DocumentRange.GetText(-1)` reads the whole document (slow on big documents). `GetVisibleRanges()` gives what is on screen, which matches the brief's "read the text already visible". Microsoft's own performance note: "The Text control pattern relies on cross-process calls for most of its functionality, so it does not provide a caching mechanism"; one `GetText` per character is a round trip each; read "moderately sized blocks" ([Understanding Performance Issues](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-understandingperformanceissues)).
- **Cost:** no published numbers; expect ~1–10 ms per call to a healthy app, more for Electron under load, and tens of ms for the first call to a Chromium process while it builds the tree. Hence: a dedicated **context thread** (`CoInitializeEx(COINIT_MULTITHREADED)`; never the UI thread), reads triggered by focus change and by an idle timer (e.g. 250 ms after the last keystroke), plus the one speculative read per word described in 2.7. Keep a cache: visible text, caret rect, font attributes, element runtime id. Use `SendMessageTimeout`-like discipline: every UIA call has to tolerate the app being hung (UIA calls have internal timeouts; set `IUIAutomation2::put_ConnectionTimeout` and `put_TransactionTimeout` low, e.g. 500 ms).
- **Font for ghost text:** `GetAttributeValue(UIA_FontNameAttributeId / UIA_FontSizeAttributeId / UIA_ForegroundColorAttributeId)` on the range before the caret. Office and RichEdit answer; Chromium answers for some; many return "mixed"/not supported. Fallback: estimate the font size from the caret rectangle height.
- **Verification/truth:** `TextChanged`/`TextSelectionChanged` events (`AddTextEditTextChangedEventHandler`, `UIA_Text_TextSelectionChangedEventId`) tell us what the app did. Optional in v1; the post-injection read-back is enough.

### 5.2 MSAA / IAccessible / IAccessible2
- `AccessibleObjectFromWindow(hwnd, OBJID_CARET)` + `accLocation` gives the caret rectangle for apps that answer it: Chromium does when a11y is on (it also fires `EVENT_OBJECT_LOCATIONCHANGE` with `OBJID_CARET` on every caret move, see `ax_system_caret_win.cc`), Firefox does. A `SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE)` filtered on `idObject == OBJID_CARET` is the **push** way to track the caret in Chromium, Firefox and Win32 (the system caret fires it too); Raymond Chen shows the hook setup ([Old New Thing](https://devblogs.microsoft.com/oldnewthing/20260108-00/?p=111973)). Reports conflict on whether `OBJID_CARET` always works in Chrome from outside ([Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/818647/how-to-get-caret-position-in-any-application-from) says no, a Mozilla thread says yes once a11y is enabled); test with UIA on first.
- IAccessible2 (`IAccessibleText`: `caretOffset`, `characterExtents`, `textBeforeOffset`) is Chromium's and Firefox's richer legacy text API. Since UIA is now native in Chromium, prefer UIA and keep IA2 out unless an old Electron app needs it.

### 5.3 The caret rectangle ladder (for the overlay)
1. UIA `GetCaretRange().GetBoundingRectangles()`; if empty (degenerate ranges often return nothing), take the last character before the caret and use its right edge.
2. `OBJID_CARET` via `IAccessible::accLocation`.
3. `GUITHREADINFO.rcCaret` (+ `ClientToScreen` on `hwndCaret`).
4. None → no ghost text at the caret. Either skip ghost text or show it in a small fixed strip (bottom of the focused window) for game profiles.

All coordinates must be handled in physical pixels with per-monitor DPI awareness (`PROCESS_PER_MONITOR_DPI_AWARE_V2` in the manifest; `GetDpiForMonitor`), because UIA returns screen coordinates in physical pixels for DPI-aware clients only.

---

## 6. How existing products do it

| Product | Keystroke source | Injection | Context | Notes |
|---|---|---|---|---|
| **Windows text suggestions (hardware keyboard)** | TSF, inside the system input stack | TSF composition | TSF document | Only in TSF-aware apps; opt-in in Settings → Typing; "often fails to suggest quickly" per press reports; PhraseExpress tells users to turn it off because it interferes with injected text ([PhraseExpress FAQ](https://www.phraseexpress.com/support/faq/)). **Tell the user to turn it off** when our app is on. |
| **Espanso** (Rust, open source) | **Raw Input** (`RIDEV_NOLEGACY \| RIDEV_INPUTSINK`, `WM_INPUT`), hotkeys via `RegisterHotKey`; `ToUnicodeEx` with flags `1<<2 \| 1`; layout from the foreground thread, cached ([espanso-detect native.cpp](https://raw.githubusercontent.com/espanso/espanso/dev/espanso-detect/src/win32/native.cpp)) | `SendInput` `KEYEVENTF_UNICODE`, all events of a string in one call, optional per-event delay variants, `dwExtraInfo = 0`; clipboard backend as an option ([espanso-inject native.cpp](https://raw.githubusercontent.com/espanso/espanso/dev/espanso-inject/src/win32/native.cpp)) | None | Does not block keys at all, so it cannot conflict with shortcuts: it only reacts after a trigger is complete, then backspaces and types. It cannot implement an accept gesture. Good model for *not* breaking shortcuts; too weak for us. |
| **AutoHotkey hotstrings** | LL keyboard hook; recognizer resets on mouse click (unless `NoMouse`) | automatic backspacing then Send (`SendInput` mode by default; `SP`/`SE` options) | None | End characters (space, punctuation, Enter, Tab) trigger; `*` = immediate. Known interleaving bug when another hook exists; the fix is to buffer input while sending ([Hotstrings](https://www.autohotkey.com/docs/v2/Hotstrings.htm), [Buffered hotstrings](https://www.autohotkey.com/boards/viewtopic.php?p=565359)). Hotkeys do not work in elevated windows unless AHK has UI Access or runs as admin ([AHK FAQ](https://www.autohotkey.com/docs/v2/FAQ.htm)). |
| **PhraseExpress** | keyboard hook | keystroke simulation for short text; clipboard (copy, switch, paste, restore) for long/formatted; auto-switches by length; per-app method override | None | Warns about Windows text suggestions and hotkey collisions ([features](https://phraseexpress.com/features), [FAQ](https://www.phraseexpress.com/support/faq/)). |
| **Lightkey** | hook (closed source) | injection | likely UIA/Office object model | Native Office integration; "virtually every desktop app"; browsers need an extension and users report it lacking; one reviewer reports conflicts when Microsoft's text prediction is on ([lightkey.io](https://lightkey.io/), [review](https://thewindowsclub.com/lightkey-windows-review)). Confirms: browsers are the hard case; the extension route exists because the a11y route is uneven. |
| **Grammarly for Windows** | — | — | **UIA TextPattern** (native apps must expose it; web: `textarea`/`contenteditable`, not `<input>`) | Floating widget, blocked in "sensitive" fields (passwords, cards) ([Grammarly integration guide](https://help.superhuman.com/hc/en-us/articles/46242102540813-How-do-I-integrate-Grammarly-with-my-website-or-application), [support](https://support.grammarly.com/hc/en-us/articles/4412816078349)). This is the closest existing product to our Tier 1. |
| **Cotypist (macOS)** | CGEvent tap + **macOS Accessibility API** | AX / keystrokes | AX text of the focused element | Inline ghost text in the app's font; works in most native fields and many Electron/web ones; Google Docs needs its accessibility mode, Arc/Dia a browser toggle; the developer spent 18 months on "system-wide" because AX was built for screen readers and each OS update can break it ([cotypist.app](https://cotypist.app/), [implicator.ai](https://www.implicator.ai/cotypist-the-german-indie-behind-ai-autocomplete-everywhere/)). The exact analogue of hook + UIA on Windows. Expect the same long tail. |

Takeaways: nobody ships a TIP for this. The serious products pair a hook with the accessibility API (Grammarly, Cotypist). The expanders prove `SendInput` Unicode + backspaces is the standard injection, and that input buffering during injection is needed.

---

## 7. Edge cases

- **Password fields:** `UIA_IsPasswordPropertyId` on the focused element; `ES_PASSWORD` style on classic `Edit` controls; browsers flag `<input type=password>` as password in UIA. Hard off (no model, no overlay, no corrections, no context read). Also treat the Windows credential UI (`CredentialUIBroker.exe`, `consent.exe`) and browsers' basic-auth dialogs as off by process/class.
- **Elevated windows (UIPI):** a medium-integrity process's LL hook does not receive keys going to a high-integrity window ("a non-elevated program cannot spy on input intended for an elevated program", [AHK FAQ](https://www.autohotkey.com/docs/v2/FAQ.htm)), `SendInput` into them is silently dropped, and UIA reads are restricted. Options: (a) accept it: elevated windows are rare for a typing user (Task Manager, regedit, admin terminals), show "off (elevated window)" in the tray; (b) **uiAccess=true** in the manifest: requires an Authenticode-signed binary installed under Program Files; then hooks, `SendInput` and UIA work across levels, and even on the secure desktop ([UIAccess secure locations](https://technet.microsoft.com/de-de/itpro/windows/keep-secure/user-account-control-only-elevate-uiaccess-applications-that-are-installed-in-secure-locations)); (c) run as admin: everything the app launches is elevated too; bad default. Recommendation: (a) now, (b) as an optional "elevated mode" later if the user cares; a self-signed cert added to the machine's trusted root works for a personal machine.
- **Secure desktop (UAC prompts, lock screen, Ctrl+Alt+Del):** no hooks, no UIA, no overlay. Nothing to do; just do not crash when the foreground window is unknown (`GetForegroundWindow()` can be null).
- **Games and fullscreen:** exclusive fullscreen hides any overlay (borderless windowed is fine). Game profiles are opt-in per executable; everything else that looks like a game (no UIA, no caret, DirectX window class) is off. Anti-cheat: a LL hook and `SendInput` from another process are what macro tools do; WoW already tolerates WowHelper. Other games may flag it; keep the game tier opt-in.
- **Remote Desktop:** `mstsc.exe` / `msrdc.exe` (class `TscShellContainerClass`) show a remote screen; the hook sees keys locally but the text lives remotely; UIA sees a bitmap. Off by process. Same for VMs (VMware, VirtualBox, Hyper-V `vmconnect`) and Parsec/Moonlight.
- **Terminals and code editors:** Windows Terminal, conhost, VS Code, JetBrains, Vim/Neovim, Sublime, Notepad++ — default **off** (identifiers, commands, Vim normal mode). Per-app toggle to on for prose files, later.
- **Clipboard safety** (if the clipboard is used for the translate feature or game profiles): save and restore the previous contents (text and the other formats, or at least text), retry `OpenClipboard` (WowHelper already does), and **exclude our transient items from Clipboard History and cloud sync** by also setting the format `ExcludeClipboardContentFromMonitorProcessing` ([clipboard formats](https://learn.microsoft.com/en-us/windows/win32/dataxchg/clipboard-formats#cloud-clipboard-and-clipboard-history-formats)); otherwise every pasted correction lands in Win+V. Never use the clipboard on the autocorrect path; only for long replacements.
- **Apps with their own autocorrect (Word, Outlook, Teams, browsers' spellcheck):** two autocorrects fight (Word may re-capitalise or smart-quote what we type; our read-back then disagrees). Rule: in Office, either off by default or "Office profile" that defers to Word for capitals/quotes. Also disable Windows' hardware-keyboard text suggestions (section 6).
- **Keyboard layout switching:** the user may have both FR and EN-US layouts. Re-read the foreground thread's `HKL` on every focus change and on `WM_INPUTLANGCHANGE`-like events (we do not get the message; poll the `HKL` on the idle timer too). The dictionary language guess must not depend on the layout.
- **Multiple instances / other hooks:** WowHelper's hook, AHK, remapping tools (kanata, PowerToys Keyboard Manager). Hooks chain; whoever installed last is first. Our hook must tolerate seeing a remapped key (we see the *remapped* event if the remapper is after us in the chain... no: later-installed hooks run first and may swallow or re-inject; we may see both the original (swallowed later? no, a swallow stops the chain) and the injected one). Practical rule: treat `LLKHF_INJECTED` events without our marker as typed text if they are printable, and keep our hook re-installed periodically so we sit first.

---

## 8. Ghost text overlay, accept gesture, hotkeys

### 8.1 The overlay window
- `WS_POPUP` with `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`. `WS_EX_TRANSPARENT` + layered = click-through; `WS_EX_NOACTIVATE` keeps focus where it is; `WS_EX_TOOLWINDOW` keeps it out of Alt+Tab and the taskbar. Show with `ShowWindow(SW_SHOWNOACTIVATE)` and `SetWindowPos(HWND_TOPMOST, …, SWP_NOACTIVATE)`.
- Draw with `UpdateLayeredWindow` and a premultiplied 32-bit ARGB bitmap (GDI `CreateDIBSection`, text via DirectWrite/Direct2D onto it, or `DrawTextW` on a GDI DC with `AlphaBlend`-friendly handling). One `UpdateLayeredWindow` per content or position change is flicker-free (the compositor swaps the whole surface). Never repaint on a timer; update only on new suggestion / caret move / hide. Hide instantly (`SW_HIDE`) on any real key that is not the accept gesture; show after a short debounce (~80–120 ms after the last keystroke) so it does not flash on every letter.
- Font: match the target's family and size when UIA gives them; else derive the size from the caret height; colour: the field's foreground at ~45% alpha (ghost). Position: left edge at the caret's right edge, baseline aligned to the caret rect bottom minus descent. In a multi-line field with wrapping, long suggestions can overflow the field's right edge: clip to the focused element's bounding rect (UIA `BoundingRectangle`) or show one line only.
- Keep the overlay on the UI thread; feed it positions from the context thread.

### 8.2 Swallowing the accept gesture only while a suggestion is shown
Yes, this works and it is the key to "never steal a key the app needed": the hook consults an atomic `SUGGESTION_VISIBLE` (set by the engine when the overlay is shown, cleared when hidden). Only then does the gesture key-down return 1 (swallowed) and the matching key-up is swallowed too (Mosaic's `SWALLOW_UP` pattern). When no suggestion is visible the key passes untouched, so the app's own meaning of that key is never affected outside the ~1–3 s window a suggestion is shown. Add: the suggestion must have been visible for at least ~150 ms before a gesture can accept it (otherwise a key typed at the moment the overlay appeared gets eaten).

### 8.3 Choosing the accept gesture
Judge each by: how often the user presses it legitimately *at the end of the text they are typing* while a suggestion is up.

- **Tab:** moves focus in browser forms and dialogs; indents in editors; accepts completions in VS Code/Copilot (same meaning, actually), completes in terminals. Swallowed only while a suggestion is up, the worst case is "I wanted the next field and got a word". Medium conflict. Fine as an *option*, not the default.
- **Right arrow:** at the end of a single-line field, Right does nothing; in a multi-line field it moves to the next line only if there is one. Ghost text is only ever shown at the end of the typed text, so a Right press there has almost no legitimate meaning. Fish shell and Cotypist/Copilot-style "accept with →" are established. **Lowest conflict. Recommended default.** (Add Ctrl+Right = accept one word, a common refinement.)
- **End:** same no-op logic as Right at the end of text; a good secondary.
- **Double-tap space:** the user's suggestion. Conflicts: people who type two spaces after a period (the second space becomes an accept), and the iOS/macOS/Windows touch-keyboard habit "double-space inserts a period" (Windows has this as a touch-keyboard setting; it does not apply to hardware keyboards). Also the timing window (~250–300 ms) is exactly the gap of a normal fast typist between a space and the next word's first letter, so the detector must look at space-space specifically, not space-then-anything. Workable, medium conflict, and it only exists while a suggestion is visible. Offer it as an option; let the first space show the suggestion and the second accept it.
- **Ctrl+Space:** IME toggle for CJK users, trigger-suggest in VS Code, set-mark in Emacs. Editors are off anyway, but it is a modifier combo and we promised Ctrl combos pass through. Avoid.
- **Shift+Space, Enter, Alt+…:** Enter sends messages in every chat app: never. Shift+Space is a non-breaking space in Word and page-up in browsers: avoid.

Default: **Right arrow** (and End). Options: Tab, double-tap space. All swallowed only while a suggestion is visible and ≥150 ms old.

### 8.4 On/off and translate hotkeys: `RegisterHotKey` vs the hook
- `RegisterHotKey` is the right tool for modifier combos: it fails loudly if another app owns the combo (Mosaic reports "already used by another app"), uses `MOD_NOREPEAT`, and needs no hook work. The hook is only for context-dependent, modifier-less keys (the accept gesture).
- **Avoid Ctrl+Alt+letter for a French user: it is AltGr+letter on AZERTY** (`€`, `@`, `#`, `{`…). This rules out the usual "Ctrl+Alt+T" defaults. Also avoid WowHelper's Ctrl+Shift+F9–F12 (its addon handshake) and Ctrl+Shift+F10 (chat open).
- Candidates that no common app uses: three-modifier combos (`Ctrl+Shift+Alt+X`), `Win+Shift+letter` (check: Win+Shift+S snip, Win+Shift+M/arrows window management, Win+Shift+Enter), `Win+Alt+letter` (Win+Alt+R/G/B are Xbox Game Bar; Win+Alt+D was Windows 11 widgets), `Pause/Break`, `Scroll Lock`, F13–F24 if the keyboard has them. Proposed defaults: **translate = Ctrl+Shift+Alt+T** (hold Ctrl+Shift+Alt with the left hand, a chord no app or AltGr uses), **on/off = Ctrl+Shift+Alt+A** (or `Pause`), both rebindable in the tray settings with the same validation as Mosaic's `hotkey::parse`. When the game profile says "chat closed" and WoW is in front, unregister the translate hotkey or make it require an open chat box (the three-modifier chord is unlikely to be a WoW keybind, but check the user's bindings).
- The translate hotkey's job: select the current sentence (or use the current selection), read it (UIA, or Ctrl+C fallback with clipboard restore), call BridgeControl off-thread (hundreds of ms), then replace via one `SendInput` or a paste. Show progress in the overlay; if focus changed meanwhile, drop the result.

---

## 9. Recommended architecture

### 9.1 Tiers by app capability
| Tier | Detected by | Autocorrect | Ghost text | Context | Examples |
|---|---|---|---|---|---|
| **1 Full** | UIA Edit/Document, not read-only, not password, TextPattern present | yes, verified by UIA read-back before and after injection | at the UIA/`OBJID_CARET` caret rect | visible text + words around the caret | Chrome/Edge/Firefox fields, Electron (Discord, Slack, VS Code when enabled), Word/Outlook (Office profile), Notepad, WPF/WinUI apps, Win32 Edit/RichEdit |
| **2 Blind** | UIA says editable but no TextPattern; or `GUITHREADINFO` caret only | yes, current word only, no read-back, conservative dictionary (no proper-noun guesses) | at `rcCaret` if any, else none | none | Qt apps without a11y, Java, odd custom controls |
| **3 Game profile** | per-exe opt-in + "chat open" signal (addon strip/pixel) | current word only, high-confidence corrections only | fixed strip or none | none | WoW |
| **0 Off** | everything else: unknown control, password, elevated, RDP/VM, terminals/editors, secure desktop, IME composing | no | no | no | — |

Per-app overrides (on/off, injection method, delay, defer-to-app-autocorrect) stored by executable name.

### 9.2 Threads
1. **Hook thread** (dedicated, high priority, bare message loop): `WH_KEYBOARD_LL` + `WH_MOUSE_LL` (button-downs only). Reads atomics: `MODE` (tier), `SUGGESTION_VISIBLE`, `HOLDING`, cached `HKL`. Does `ToUnicodeEx(…, 0x4, hkl)` with a key state built from `GetAsyncKeyState`, pushes `KeyEvent{vk, scan, flags, char?, t}` to a bounded channel. Swallows: gesture while visible; held keys while `HOLDING`; the boundary key that triggers a correction. Budget: < 50 µs typical, < 1 ms worst. Nothing else.
2. **Engine thread**: owns the word model, dead-key composer, dictionaries (Rust, in-memory, ~µs lookups), the learning store, the hold ring buffer and all `SendInput` calls. Precomputes "correct on boundary?" after every letter so the boundary itself is a lookup. Budget: < 1 ms per event; a correction = one `SendInput` + replay, < 5 ms hold.
3. **Context thread** (COM MTA): `SetWinEventHook` focus/foreground/caret-location events, UIA focused-element classification with a cache request, text reads (speculative per word, idle debounce 250 ms), caret rect, font attributes, IME open status, layout `HKL`. Publishes a `ContextSnapshot` (tier, element id, caret rect, text before caret, font) via `arc-swap` or a mutex held for microseconds. Every call bounded by UIA timeouts (~500 ms) so a hung app cannot hang us.
4. **UI thread**: tray (`Shell_NotifyIconW`), overlay window (`UpdateLayeredWindow`), optional egui settings window (winit 0.30 + egui 0.36 as in Mosaic). Receives overlay commands from the engine.
5. **Network thread(s)**: BridgeControl (translate), with cancellation on focus change. Never touched by 1–3.

### 9.3 Latency budget per keystroke
- Hook callback: ≤ 50 µs (ceiling 1 ms). The real key is **never delayed** except: the boundary key of a correction (swallowed and re-emitted within the hold, ≤ 5 ms target, 40 ms abort) and the keys typed during that hold (replayed in order).
- Engine decision after a letter: ≤ 1 ms (dictionary + model). After a boundary: 0 ms (precomputed) + one `SendInput`.
- Speculative UIA verification per word: 1–10 ms, started at the last letter, off the key path; if it is not back when the boundary arrives, either skip the correction (strict) or correct blind in Tier 1 (lenient). Start strict.
- Overlay show: 80–120 ms debounce after the last keystroke (intentional; avoids flashing). Hide: on the next key, immediately (the hook sets a flag; the UI thread hides within one frame).
- Context refresh: on focus change (one UIA batch, ~5–30 ms, first Chrome call slower), and on idle.

### 9.4 Conflict-avoidance rules (the contract)
1. The hook never swallows a key with Ctrl, Alt (left), or Win down. AltGr (right Alt + fake left Ctrl) is text, not a shortcut.
2. The hook never swallows anything when `MODE == Off`.
3. The accept gesture is swallowed only while a suggestion is visible and ≥ 150 ms old; its key-up is swallowed with it; repeats are ignored.
4. Corrections fire only on a boundary key, only for the word just typed, only when the model has not been invalidated since the word started, and (Tier 1) only when UIA agrees on the word before the caret.
5. One `SendInput` per correction; never while Ctrl/Alt/Win are down; wait ≤150 ms for Shift to lift, else skip.
6. Backspace right after a correction undoes it; three undos of the same correction teach the exception.
7. Global hotkeys are modifier combos registered with `RegisterHotKey`; never Ctrl+Alt+key (AltGr); registration failures are shown, not retried silently.
8. IME open, password field, elevated window, RDP, terminals/editors, unknown controls: off.
9. The clipboard is never used on the autocorrect path; when used, contents are restored and excluded from history.
10. All text goes in as `KEYEVENTF_UNICODE` with our `dwExtraInfo` marker; game profiles may switch to scan codes or paste.

### 9.5 Risks, ranked
1. **Hook removal after slow callbacks** (silent, permanent until re-install). Mitigation: zero-work callback, dedicated high-priority thread, periodic probe/re-install, debug timing.
2. **Corrupting the user's text** (wrong word model after clicks/arrows/paste; app transforms our input; app is slow and reorders). Mitigation: aggressive model resets, UIA verification before and read-back after, atomic `SendInput`, hold-and-replay, Backspace undo, conservative tiers.
3. **Dead keys and AltGr on AZERTY decoded wrongly** (ê, ë, €, @). Mitigation: `ToUnicodeEx` bit 0x4 plus own composition; a test matrix of every French dead-key pair; never call `ToUnicodeEx` without the flag.
4. **Chromium/Electron variance** (a11y warm-up, caret rect missing, old Electron without native UIA, Obsidian-like gaps). Mitigation: the caret ladder, per-app profiles, graceful Tier 2.
5. **Double autocorrect in Office/Teams/browsers with spellcheck.** Mitigation: Office profile, user guidance to disable Windows text suggestions, read-back disagreement = stop.
6. **Game injection**: `VK_PACKET` may be ignored; chat-open detection depends on the addon. Mitigation: experiment first; scan-code/paste fallback; opt-in only.
7. **UIPI / elevated windows**: silent no-op. Mitigation: tray status; optional uiAccess build later.
8. **Accept-gesture false positives** (two spaces, Tab to next field). Mitigation: Right arrow default, visibility + age gate, per-app disable.
9. **Interference with other hooks/injectors** (WowHelper, AHK, remappers). Mitigation: `dwExtraInfo` marker, tolerate foreign injected text, re-install to stay first.
10. **Clipboard pollution** if paste is ever used. Mitigation: restore + history exclusion.

---

## 10. Open questions and the first experiments to run

1. Does WoW's chat box accept `KEYEVENTF_UNICODE` text (VK_PACKET)? If not, does `VkKeyScanExW`-based scan-code typing work for accented letters, or is paste the only way? (30-minute test with a scratch Rust binary and WowHelper's `send_steps`.)
2. Does WoW open a Windows IME context (`IMC_GETOPENSTATUS` nonzero) when the chat edit box has focus? That would be a cheap "chat open" signal with no addon.
3. Does `ToUnicodeEx` with bit `0x4` really leave the foreground app's dead-key state alone on this machine, for every AZERTY dead key, with and without Shift, and with AltGr? Build the test matrix before anything else.
4. How long does a UIA focused-element + TextPattern read take in Chrome 138+, Discord, Word, Notepad, on this PC (cold and warm)? Do `GetCaretRange().GetBoundingRectangles()` and `OBJID_CARET` return a rectangle in each? This fixes the tiers and the overlay fallback.
5. Does the hold-and-replay scheme (2.5) keep order under a fast typist in Chrome and Word? Instrument with timestamps; measure the hold duration distribution.
6. Can a lost LL hook be detected with the injected-probe trick, or is periodic re-install the only safe option?
7. Is Chromium's `TSFImeSupport` still enabled by default in current stable (I could not fetch the file)? Only matters for a v2 TIP.
8. Does Windows Terminal's `CoreTextEditContext` expose document text to a TIP? (v2 only.)
9. Does WowHelper's hook (also on Enter) and ours coexist cleanly? Both swallow Enter in some states; decide the order and the protocol (probably: ours ignores Enter when WoW is in front and the chat is closed).

---

## Sources

Microsoft docs
- LowLevelKeyboardProc (timeouts, silent removal): https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc
- Global hooks getting lost on Windows 7 (10 strikes rule): https://learn.microsoft.com/en-nz/archive/blogs/alejacma/global-hooks-getting-lost-on-windows-7
- ToUnicodeEx (bit 2 "keyboard state is not changed", side-effects remark): https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-tounicodeex
- SendInput (atomicity, UIPI): https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-sendinput
- KEYBDINPUT (KEYEVENTF_UNICODE / VK_PACKET): https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-keybdinput
- UIA Text pattern performance: https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-understandingperformanceissues
- Clipboard history/cloud exclusion formats: https://learn.microsoft.com/en-us/windows/win32/dataxchg/clipboard-formats#cloud-clipboard-and-clipboard-history-formats
- IMC_GETOPENSTATUS / ImmGetDefaultIMEWnd: https://learn.microsoft.com/en-us/previous-versions/windows/embedded/ms905960(v=msdn.10) , https://learn.microsoft.com/en-us/windows/win32/api/imm/nf-imm-immgetdefaultimewnd
- TSF text service registration: https://learn.microsoft.com/en-gb/windows/win32/tsf/text-service-registration
- TSF 64-bit considerations: https://learn.microsoft.com/en-gb/windows/win32/tsf/64-bit-platform-considerations
- TSF text service basics (profiles, language bar): https://learn.microsoft.com/en-us/archive/blogs/tsfaware/text-service-basics
- TSF "What to do when you push a key": https://learn.microsoft.com/it-it/archive/blogs/tsfaware/what-to-do-when-you-push-a-key
- UIAccess secure locations: https://technet.microsoft.com/de-de/itpro/windows/keep-secure/user-account-control-only-elevate-uiaccess-applications-that-are-installed-in-secure-locations
- Old New Thing on caret tracking (2026-01-08): https://devblogs.microsoft.com/oldnewthing/20260108-00/?p=111973
- Microsoft Q&A, caret position in any app: https://learn.microsoft.com/en-us/answers/questions/818647/how-to-get-caret-position-in-any-application-from
- Microsoft Q&A, TSF from Rust: https://learn.microsoft.com/en-us/answers/questions/1180471/simple-example-of-using-tsf
- windows-rs TextServices bindings: https://microsoft.github.io/windows-docs-rs/doc/windows/Win32/UI/TextServices/index.html , https://microsoft.github.io/windows-docs-rs/doc/windows/Win32/UI/TextServices/trait.ITfKeyEventSink_Impl.html
- Windows text suggestions (hardware keyboard): https://blogs.windows.com/windowsexperience/2019/09/23/windows-10-tip-text-suggestions-expands-language-support/
- Edge TSF1 explainer: https://microsoftedge.github.io/MSEdgeExplainers/TSF1/explainer.html

Chromium / Firefox
- Chromium accessibility overview (off by default, on demand): https://chromium.googlesource.com/chromium/src/+/HEAD/docs/accessibility/overview.md
- Chromium accessibility design doc (EVENT_SYSTEM_ALERT / WM_GETOBJECT detection): https://chromium.org/developers/design-documents/accessibility
- Chromium accessibility switches: https://sources.debian.org/src/chromium/139.0.7258.127-1/ui/accessibility/accessibility_switches.cc
- Native UIA by default from Chrome 138: https://developer.chrome.com/blog/windows-uia-support-update ; first announcement: https://developer.chrome.com/blog/windows-uia-support
- Chromium system caret (OBJID_CARET, EVENT_OBJECT_LOCATIONCHANGE): https://sources.debian.org/src/chromium/138.0.7204.183-1/ui/accessibility/platform/ax_system_caret_win.cc
- Chromium TSFImeSupport feature snapshot: https://chromium.googlesource.com/chromium/src/+/1e10be1e17b2350ca194bcaaa5ea55378a597952/ui/base/ui_base_features.cc
- Chromium Intent to Ship autocorrect="off" via TSF (2026): https://groups.google.com/a/chromium.org/g/blink-dev/c/pIecMZqlWA8
- Firefox TSF enabled: https://bugzilla.mozilla.org/show_bug.cgi?id=1037328 ; static pref commit: https://source-hub.etos-pro.ru/mozilla/gecko-dev/commit/6facd41997580615ea87f9821b4e5d16ac26ebdb
- Firefox system caret for ATs: https://bugzilla.mozilla.org/show_bug.cgi?id=1364544
- Firefox ToUnicodeEx dead-key bug: https://bugzilla.mozilla.org/show_bug.cgi?id=880971

Products
- Espanso detect (Raw Input, ToUnicodeEx flags): https://raw.githubusercontent.com/espanso/espanso/dev/espanso-detect/src/win32/native.cpp
- Espanso inject (SendInput Unicode): https://raw.githubusercontent.com/espanso/espanso/dev/espanso-inject/src/win32/native.cpp
- AutoHotkey Hotstrings: https://www.autohotkey.com/docs/v2/Hotstrings.htm ; Buffered hotstrings: https://www.autohotkey.com/boards/viewtopic.php?p=565359 ; FAQ (UAC, UI Access): https://www.autohotkey.com/docs/v2/FAQ.htm
- PhraseExpress FAQ and features: https://www.phraseexpress.com/support/faq/ , https://phraseexpress.com/features
- Lightkey: https://lightkey.io/ ; review: https://thewindowsclub.com/lightkey-windows-review
- Grammarly integration guidance (UIA Text Pattern): https://help.superhuman.com/hc/en-us/articles/46242102540813-How-do-I-integrate-Grammarly-with-my-website-or-application ; Grammarly support: https://support.grammarly.com/hc/en-us/articles/4412816078349 ; Obsidian report: https://forum.obsidian.md/t/inconsistent-popup-from-grammarly-desktop-app-on-windows/72797
- Cotypist: https://cotypist.app/ ; background: https://www.implicator.ai/cotypist-the-german-indie-behind-ai-autocomplete-everywhere/
- WoW API EditBox:IsInIMECompositionMode: https://warcraft.wiki.gg/wiki/API:EditBox_IsInIMECompositionMode
- Wine note on KEYEVENTF_UNICODE and Raw Input: https://list.winehq.org/archives/list/wine-gitlab@list.winehq.org/message/7JMALYIKSXWGD6O6IZPNZXO4NJON3TNM

Local code read
- H:\MKOProjects\Mosaic\v3\src\sys\kbhook.rs , H:\MKOProjects\Mosaic\v3\src\sys\hotkey.rs
- C:\games\WowHelper\src\voice.rs , C:\games\WowHelper\src\gesture_io.rs , C:\games\WowHelper\src\tray.rs
