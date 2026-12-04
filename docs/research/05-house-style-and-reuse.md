# 05 · House style and reuse

What the two existing apps (Mosaic, WowHelper) already do that WinAutocorrect should copy, adapt
or skip. Read only; nothing in those projects was changed. Written 2026-12-03.

Paths used below:

- `M/` = `H:\MKOProjects\Mosaic\v3\` (code) and `H:\MKOProjects\Mosaic\` (build, releases)
- `W/` = `C:\games\WowHelper\`

`file:line` points at the version on disk today (Mosaic last published 2026-11-15, WowHelper
last commit 2026-12-03).

## 0. Dailies and TOOLS.md: not on this PC

`M/src/ui/settings.rs:1-2` says the settings window follows "the family's settings design
(Dailies is the reference; the rules are in TOOLS.md §6)". Neither file exists on this machine:

- Searched `H:\`, `C:\Users\miche`, `C:\games`, Documents, every drive letter, for `TOOLS.md` and
  `*dailies*`. No hit.
- The references in Mosaic name shared crates that are not here either: `dailies-core::marks`
  (`M/src/board/marks.rs:1`), `kit_gfx::soft` (`M/src/gfx/soft.rs:3`), `kit-ui`
  (`M/src/ui/palette.rs:8-9`, `M/docs/FABLE-PLAN.md:86`).
- Mosaic's memory notes say its main development happens on another PC, DM0060
  (`C:\Users\miche\.claude\projects\H--MKOProjects-Mosaic\memory\two-machine-workflow.md`).
  Dailies and TOOLS.md are most likely there.

So the rules below are read off Mosaic's implementation (the only copy of the family design on
this PC) and off the two quotes of TOOLS.md §6 that Mosaic keeps:

> "a label is a few words and does the work; a description only where the label can't, and then
> one short sentence. No explanations of how the feature works." (`M/src/ui/settings.rs:160-161`)

> "pages, search, a row per option, reset dots, section and full reset, the version"
> (`M/docs/FABLE-PLAN.md:82`)

If the user can fetch TOOLS.md from DM0060, put it in `docs/research/` and re-check section 1.

## 1. UI / UX conventions

### 1.1 The settings window (Mosaic is the model)

`M/src/ui/settings.rs` (1343 lines, 5 tests). Its structure, in the order the code has it:

| Part | Rule | Where |
|---|---|---|
| Opening | A modal over the app (`egui::Modal`), backdrop black alpha 120, frame SURFACE2 with BORDER2 stroke, radius 10, big shadow. A click outside closes it. | `:1223-1225`, `:1265` |
| Size | Remembered in settings (`settings_size`). Min 720x460. First time: 60% of the window, clamped 960-1180 by 660-820. Resize grips on the right, bottom and corner; both sides move so it stays centred. | `:1162-1165`, `:1247-1262` |
| Sidebar | 220 wide (`SIDEBAR`), fill SURFACE. Title "Settings" semibold 17. Then the search box (icon, field, clear button; accent border when focused; hint "Search  (Ctrl+F)"). Then one row per page: 32 high, icon at x+14 in `icons(14)`, title at x+40, selected = accent_lo fill + a 3 px accent bar on the left + semibold; hovered = SURFACE3; a hit count on the right while searching; pages with no hit are dimmed. | `:286`, `:928-986` |
| Sidebar bottom | "Reset all settings…" (frameless button), a green check + "Changes are saved automatically" (11, DIM), and `"{app} {CARGO_PKG_VERSION}"` (10.5, DIM). | `:987-999` |
| Pages | An enum with `title()`, `about()` (one line under the title), `icon()` (Segoe Fluent glyph) and `word()` (its name in scripts). `Page::ALL` fixes the order. | `:20-93` |
| Rows | One `const ROWS: &[Row]` table. A Row is page, group, label, what (description), also (extra search words), kind, reset fn, control fn. Adding an option = adding one row; search, dots, resets and the palette pick it up. | `:8-9`, `:105-151`, `:163-214` |
| Row kinds | `Inline` (control right of the label, under it when the window is narrower than 500), `Wide` (control under the label, full width: paths, lists), `Whole` (the control draws the whole row: account cards). | `:95-103`, `:857` |
| Row layout | Label 13.5 TEXT; description 12 MUTED only when it adds something; control column 42% of the width clamped 210-340, centred on the text; 28 px gap. | `:849-874` |
| Reset dot | A changed option gets an accent dot (r 3, 4 on hover) 10 px left of its label; click resets that one option. "Changed" = applying the row's reset fn to a clone changes it. | `:137-144`, `:875-883` |
| Cards | Rows of one group share a card: fill `#1b1b1b` (`CARD`), BORDER2 stroke, radius 8, inner margin 20x14; a BORDER hairline between rows (12 above, 13 below). Group title above the card: uppercase, semibold 10.5, DIM, letter spacing 0.8. While searching the title is "Page  ›  group" and clicking it opens the page. | `:283-287`, `:886-918` |
| Header | Page title semibold 20, the `about` line 12.5 MUTED, a close (×) button and "Reset section" (enabled only when something on the page changed) at the top right; a BORDER hairline under the header (78 high). | `:1002-1041` |
| Search | Every word typed must appear in label + what + also + group + page title. Hits are marked with an accent-tinted background in the text (`marked`). "No results" state: a big dim search glyph. | `:146-150`, `:289-323`, `:1048-1055` |
| Resets | "Reset section" and "Reset all" open a small confirm modal that lists the labels that will change; Enter confirms, Esc cancels. Options with `reset: None` (accounts, API key) are never reset, and the confirm text says so. | `:1061-1112` |
| Live apply | No OK button. Each frame: clone the settings before, draw, then `apply(app, &before)` diffs and acts (start/stop workers, mark dirty flags) and saves. | `:6`, `:1114-1150`, `:1276` |
| Keys | Esc closes (first clears the search if any); Ctrl+F focuses the search; Ctrl+, toggles; Up/Down change page when nothing has focus; Tab never leaves the window; a shortcut being recorded takes every key. | `:1167-1219` |
| Widgets | `switch` (34x18 pill, animated, accent when on, focus ring), `chip` (one of a few choices), `field` (single line, infinite width, margin 8x5), `small_button` (24 high, 12 pt), `keycap` (mono 11.5 in a SURFACE4 box), `note` (11.5 coloured line under a control), `status` (dot + words). | `:325-397` |
| Hotkey row | A mono button showing the shortcut ("None" / "Press shortcut…"), `selected` while recording; a red status line under it when registration failed. | `:hotkey_ctl` (search `fn hotkey_ctl`) |
| Secrets | A password `TextEdit` with hint "Optional". | `fn ai_key_ctl` |
| Tests | Every option that resets goes back to default; a section reset touches only its page; search finds by label/description/extra words; every page has rows and labels are unique (labels are the rows' ids). | `:1282-1343` |

WowHelper has no settings window of this kind. Its pages (`W/src/ui/view.rs:13-24`) are feature
pages (Moments, Tape, Feels…); its options sit on cards with a `default_button` ("Default",
enabled only when the value differs, `W/src/ui/theme.rs:449-452`). Follow Mosaic for
WinAutocorrect's settings; take WowHelper's page frame helpers (below) for anything that is not an
option list (a dictionary editor, a log view).

### 1.2 Theme tokens

Mosaic `M/src/ui/theme.rs` (245 lines) and `M/docs/UI-PHILOSOPHY.md` are the source. WowHelper's
`W/src/ui/theme.rs` (489 lines) is the same structure in a warm gold variant (Gamepad
Companion's skin). WinAutocorrect is a desktop utility, not a game companion: use Mosaic's
neutral palette, and borrow WowHelper's helper widgets.

Colours (`M/src/ui/theme.rs:8-22`; the same table in `UI-PHILOSOPHY.md:15-36`):

```
BG #080808  SURFACE #0f0f0f  SURFACE2 #161616  SURFACE3 #1e1e1e  SURFACE4 #262626
BORDER #242424  BORDER2 #2e2e2e
TEXT #e0e0e0  TEXT2 #a0a0a0  TEXT3 #606060  TEXT4 #333333
GREEN #4caf7d  RED #e05555  DEFAULT_ACCENT #8b6fd4 (muted purple)
accent_lo = accent at alpha 31 (selected backgrounds); accent_glow = alpha 64 (focus rings)
```

Rule: "never introduce a new color. Every state is expressed through this palette — opacity,
tinting with --accent-lo, or layering surfaces." (`UI-PHILOSOPHY.md:38`). "Not a light-mode
app." (`:142`). Mosaic lets each library pick its accent from `PROJECT_COLORS` (`theme.rs:24`);
WinAutocorrect can keep one.

Fonts (`theme.rs:117-173`; WowHelper `theme.rs:122-144` is a shorter copy): loaded from
`%WINDIR%\Fonts`, nothing bundled. `segoeui.ttf` → Proportional; `seguisb.ttf` → family `"sb"`
(semibold, `theme::semibold(size)`); `SegoeIcons.ttf` else `segmdl2.ttf` → family `"icons"`
(`theme::icons(size)`); `seguiemj.ttf` appended for emoji. Every family falls back through
Segoe → icons → egui defaults, so a missing file never breaks text.

Icons: Segoe Fluent Icons code points as `&str` consts in `pub mod icon` (`theme.rs:46-98`,
e.g. `SETTINGS "\u{E713}"`, `SEARCH "\u{E721}"`, `CLOSE "\u{E711}"`, `KEYBOARD "\u{E765}"`,
`CHECK "\u{E73E}"`). They are drawn as text with `RichText::new(icon::X).font(theme::icons(14.0))`
or `painter.text(...)`. No image icons in the UI. The app icon is the exception: a PNG for the
window/taskbar (`M/src/main.rs:148-153`) and `assets/app.ico` embedded by the build (section
2.14). WowHelper draws its tray icon in code (`W/src/icon.rs`).

Style (`theme.rs:175-245`; WowHelper `:146-210` identical in shape): text styles Small 10.5,
Body 13, Button 13, Heading semibold 15, Monospace 12; `item_spacing (6, 4)`, `button_padding
(8, 3)`, `interact_size.y 24`, scroll bar 6 floating, `tooltip_delay 0.35`, `selectable_labels
false`, `animation_time 0.14`; `Visuals::dark()` then panel_fill SURFACE, window_fill SURFACE3,
extreme_bg SURFACE (text wells darker than dialogs), window radius 8, menu radius 6, widget
radius 4, `hovered/active.expansion 0`, active stroke = accent, selection = accent_lo x2,
cursor = accent 1.5.

Type scale (`UI-PHILOSOPHY.md:48-58`): "compressed — there are no large headings. Size hierarchy
is achieved through weight, letter-spacing, and color, not point size." Section labels 9.5 bold
uppercase 1 px spacing in TEXT3. WowHelper names the steps as consts: PAGE 18, TITLE 15, BODY 13,
SMALL 12, CAPTION 11, HERO 22 (`W/src/ui/theme.rs:295-301`), plus PAD 16, GAP 8, ROW_H 26,
LIST_W 250 (`:290-293`). Copy those consts.

WowHelper's reusable widgets (`W/src/ui/theme.rs`): `section` (:213), `chip` (:221), `segmented`
(:230), `icon_button` (:250), `list_row` (:262, truncates with a tooltip), `page_header`
(:308), `ghost` (:331), `empty` state (:337), `loading` (:354), `tag` (:364), `icon_toggle`
(:370), `note` (:376), `card` (:384), `search` / `search_submit` (:394-417), `status_dot`
(:429), `primary` / `secondary` (:436-441), `default_button` (:449). Each is 5-20 lines and
depends only on the theme consts. Its `contrast_tests` (`:454-488`) check TEXT3 ≥ 4.5:1 on every
surface: keep that test with Mosaic's colours.

Motion (`M/src/ui/motion.rs:1-4`): "motion explains a change, it never delays one … settles in
under 200 ms, costs O(visible) and asks for no frame once settled." Tokens: 140 ms transitions,
`CHASE 19/s`, nothing overshoots; `UI-PHILOSOPHY.md:125`: "No layout animations."

### 1.3 The command palette

`M/src/ui/palette.rs` (716 lines). Ctrl+K; "600 wide under the top bar, fuzzy matching, arrows
choose, Enter runs, Esc closes" (`:1-6`). One `Item { section, title, detail, keys, also, deep,
act }` (`:109-120`); items are gathered when it opens (`:137`, `:151`); `deep` items (thousands
of folders/tags) appear only once something is typed; sections in a fixed order (`:37-55`);
settings pages are palette entries (`Act::SettingsPage`, `:95`; `settings::pages()` at
`settings.rs:275-278`). The `score` function is "Dailies' own, kept identical so both palettes
rank alike" (`:8`): copy `score` verbatim if a palette is wanted. For WinAutocorrect a palette is
optional (a tray app with few commands); the settings search already covers options.

### 1.4 Toasts

`M/src/ui/mod.rs:478-502` (`App::toast` at `M/src/app.rs:625-629`, at most 4 kept). Bottom
centre, stacked 40 px apart, 32 high, fill SURFACE4, BORDER2 stroke, radius 8, a 3 px GREEN or RED
bar on the left (`ok: bool`), text 12.5. Lifetime 3.2 s: fade in 0.14 s, fade out the last 0.3 s.
Frames are requested only while fading (`request_repaint_after`, `:499-501`); in between it is a
still picture. `UI-PHILOSOPHY.md:135`: "Toasts for all async feedback — never block the UI with
spinners for actions." Also an "Undo" toast with a clickable word (`:506-519`).

WowHelper has a second kind of toast that matters more here: a notice card drawn in a
click-through layered window over another app's window (`W/src/overlay.rs:6-9`, `:270+`): gold
title, softer second line, dark panel, thin border, slid in from the right. That is the pattern
for a "Translated · Ctrl+Z to undo" notice next to a text field.

### 1.5 How the window is made (winit + egui + own D3D11 painter)

Both apps: winit 0.30 `ApplicationHandler` + `EventLoop::with_user_event()`, an `egui::Context`,
`egui_winit::State` for input, and a hand-written Direct3D 11 painter. No eframe, no wgpu, no
glow.

- Mosaic: `M/src/main.rs:133-219` (`resumed`: attributes, hwnd, dark title bar, early paint, D3D
  device, fonts, style, first frame before showing); painter `M/src/gfx/egui_painter.rs`
  (229 lines; header `:1-4`: premultiplied gamma-space vertex colours into a UNORM back buffer,
  `PaintCallback` for custom GPU passes); device/swapchain `M/src/gfx/mod.rs` (FLIP_DISCARD,
  `FRAME_LATENCY_WAITABLE_OBJECT`, `SetMaximumFrameLatency(1)`, wait on the handle before
  sampling input: `:2`, `:18`, `:101`, `:132`, `:232`, `:256`). Shaders compiled at build time
  by `M/build.rs` with `D3DCompile` into `OUT_DIR/*.dxbc`.
- WowHelper: `W/src/ui/gfx.rs` (header `:1-2` "modelled on Mosaic's painter"), 2 buffers
  `R8G8B8A8_UNORM` FLIP_DISCARD (`:91-101`), HLSL inline compiled at start (`:13-43`), blend
  ONE / INV_SRC_ALPHA (`:136-148`), `Present(1, DO_NOT_WAIT while the window is being moved)`
  (`:362`). Window: `W/src/ui/mod.rs:84-139`; paint: `:159-215`.

For WinAutocorrect copy WowHelper's `gfx.rs` (it is the small self-contained one, ~380 lines)
but compile the two shaders in `build.rs` as Mosaic does, so nothing compiles at sign-in.

Dark title bar: `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)`; Mosaic also sets
`DWMWA_CAPTION_COLOR` to SURFACE (`M/src/main.rs:954-962`; WowHelper `:534-540`). Early paint:
the window class brush set to BG before the GPU is up, so the first paint is dark, not white
(`M/src/main.rs:924-934`). Window icon from an embedded PNG (`:148-153`). Window position saved
and restored, with a guard against a placement saved while minimized (`:144-147`).

### 1.6 Idle behaviour: 0 frames when nothing changes

Mosaic is the model (`M/src/main.rs:1-6`: "When nothing animates and no background work can
change the screen, no frames are produced at all (0% CPU idle)"):

- After each frame, take egui's `repaint_delay` from `viewport_output`; zero → `request_redraw`
  now; under an hour → remember `next_repaint`; else nothing (`:826-840`).
- `about_to_wait`: `ControlFlow::Wait` when no timer, `WaitUntil(t)` when one is due; results from
  worker threads wake the loop with a user event, nothing polls (`:377-386`).
- Minimized: `Wait`, no drawing (`:365-373`). `WindowEvent::Moved` draws nothing (`:281-283`).
- Hidden/minimized windows get no paint messages: a user event can pump work without a frame
  (`:116-129`).

WowHelper does the same shape (`W/src/ui/mod.rs:203-214`, `:487-505`) but repaints "at least
twice a second while open" for live status (`:488-496`) and runs a 500 ms tray timer
(`W/src/tray.rs:250`). Do not copy those two: WinAutocorrect must wake only on input, on a worker
result, or on a toast's fade. Also from WowHelper: `Occluded` tracked so a covered window never
paints (`:470`, `:494`); a subclass catches `WM_ENTERSIZEMOVE/EXITSIZEMOVE` so moves never wait in
Present (`:508-531`).

### 1.7 DPI

- WowHelper: `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` once at start
  (`W/src/screen.rs:17-21`, called from `W/src/ui/mod.rs:549`): physical pixels everywhere, which
  the screen grabbing and the overlay need. WinAutocorrect's caret overlay needs the same.
- Mosaic: `ppp = window.scale_factor()` every frame (`M/src/main.rs:744`); on
  `ScaleFactorChanged` it keeps the pixel size (`:273-280`), and a subclass replaces Windows'
  `WM_DPICHANGED` proposal so a window straddling two monitors never ping-pongs
  (`M/src/sys/mod.rs:127-182`). Copy `keep_rect_on_dpi_change` as is.

## 2. Reusable pieces

Legend: **copy** = take the file, rename strings; **adapt** = keep the design, rewrite parts;
**skip** = read for ideas only.

### 2.1 Tray icon and menu: `W/src/tray.rs` (254 lines) — adapt

A hidden window of class `"WowHelperTray"` on the UI thread (`:239-253`), `Shell_NotifyIconW`
NIM_ADD then NIM_MODIFY only when the shown state changes (`:95-128`), `WM_APP+1` callback:
left click → Open, right click → `TrackPopupMenu` after `SetForegroundWindow(hwnd)` (needed or
the menu will not close) (`:130-160`, `:192-200`). The icon is drawn in software and turned
into an `HICON` at `SM_CXSMICON` with `CreateIconIndirect` (`:51-74`), one look per state
(`:76-83`). Tooltip is multi-line. `WM_CLOSE | WM_ENDSESSION` → Quit (`:223-226`).

Coupling: `static mut STATE` holding `Arc<Shared>` and closures (`:26-41`); menu items call
`goblin`, `report`, `node_hover`. Rewrite `State` for the new app (on/off, status words), keep
the Win32 plumbing. Add what it lacks: handle `RegisterWindowMessageW("TaskbarCreated")` to
re-add the icon after an Explorer restart (grep finds none), and drop the 500 ms timer (`:250`):
refresh from the UI thread when state changes.

### 2.2 Autostart — neither app has it; new

- WowHelper: a `--tray` flag means "the tray only (at sign-in)" (`W/src/main.rs:4`, README
  `:34`), but nothing registers it. `docs/RELEASE.md`: "Start with Windows: not today. Optional
  later (HKCU `...\Run`)". The self-updater relaunches with `--tray --after-update`
  (`W/src/addons.rs:527`, `:600`; `W/src/main.rs:361-370` waits for the old tray window to go).
- Mosaic: none.

Recommendation: a "Start with Windows" switch in settings that writes/removes
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\WinAutocorrect = "<exe path>" --tray`
(`Win32_System_Registry` is already in WowHelper's feature list; `winreg 0.55.0` is also in the
cargo cache). A Run key beats a Startup-folder shortcut: no `IShellLink` COM, trivially
reversible, and the exe path updates on every launch. `--tray` = start hidden.

### 2.3 Global hotkeys: `M/src/sys/hotkey.rs` (320 lines, 4 tests) — copy

A dedicated thread owns `RegisterHotKey` (WM_HOTKEY arrives on the registering thread's queue);
re-registration is asked by posting `WM_APP+7` (`:1-3`, `:129-199`). `parse("Ctrl+Alt+B")` →
(modifiers, vk) with letters, digits, F1-F24, Space, Insert, Home, PageUp, Pause, backquote,
Mouse3-5 (`:87-127`); a shortcut without a modifier is refused unless an F-key or Pause
(`:122-125`). `capture(&events)` turns egui key events into a recorded shortcut (Esc cancels,
Delete/Backspace clears, modifiers alone wait) (`:54-85`); `clipboard_recording_event` works
around egui-winit eating Ctrl+C/V/X while recording (`:32-52`). `error(id)` gives the
registration failure text shown under the row (`:257-260`). Mouse-button shortcuts via a
WH_MOUSE_LL hook on the same thread (`:205-242`).

Depends on `parking_lot`, `crossbeam_channel`, `egui`, `winit`. Copy as is; swap the two sync
crates for `std` if they are not wanted. Wire presses to winit user events as Mosaic does
(`M/src/main.rs:199-204`).

### 2.4 Low-level keyboard hook — adapt; this becomes the core

Two small, identical patterns:

- `M/src/sys/kbhook.rs` (98 lines): `SetWindowsHookExW(WH_KEYBOARD_LL)` on its own thread with
  a bare `GetMessageW` loop (`:84-98`; header `:84-85`: "Windows waits for the hook's thread on
  every keystroke system-wide, so it must never share the busy UI thread"). Ignores
  `LLKHF_INJECTED` (`:66`). Swallows the key-up that matches a swallowed key-down (`:69-77`).
  Decides from atomics set by the UI (`HOVER`, `MAIN`) and cheap Win32 calls (`:35-60`).
- `W/src/voice.rs:1120-1173` (`mod hook`): same thread shape, `TranslateMessage/Dispatch`,
  stop by `PostThreadMessageW(WM_QUIT)`. The callback only reads modifier state and sends an
  event over `mpsc` to a worker thread (`:1073-1077`, `:1126-1140`); all work happens there.
  The decision is a pure, tested state machine `on_enter(up, ctrl, shift, alt, wow) ->
  Option<bool>` (`:1083-1118`).

Keep from both: own thread, ignore injected keys, decide in microseconds, hand off through a
channel, test the decision as a pure function. New for WinAutocorrect: the hook must see every
key, map vk + scan code to characters (`ToUnicodeEx` with the foreground thread's layout:
`GetKeyboardLayout(GetWindowThreadProcessId(fg))`), keep a typed-word buffer, and never hold the
hook longer than needed (Windows drops a hook that exceeds `LowLevelHooksTimeout`, 300 ms by
default). Neither app does any of this.

### 2.5 SendInput and clipboard paste — adapt

- Key chords: `W/src/gesture_io.rs:183-273`: `enum Step { Down(vk), Up(vk), Wait(ms) }`,
  `send_steps` splits on waits and calls `SendInput` in batches (`:255-273`); `CHORD_MS 30`.
  `W/src/voice.rs:1012-1052` (`mod keys`): `down(vk)` via `GetAsyncKeyState`, `wait_up(&[vks])`
  (1.5 s cap), `chord(mods, key)`.
- Clipboard: `W/src/voice.rs:923-1008` (`mod clip`): `OpenClipboard` retried 10 × 20 ms,
  `CF_UNICODETEXT` via `GlobalAlloc(GMEM_MOVEABLE)`, `text()`, `set()`, `wait(d)` (the AHK's
  ClipWait).
- Paste flow `paste_into_chat` (`:1362-1381`): save the clipboard text, set ours, wait for it,
  Ctrl+V chord, 150 ms, restore the saved text. `rewrite_chat_line` (`:1393+`) is the full
  copy-ask-paste round trip.

For autocorrect the hot path should not touch the clipboard at all: send `Backspace × n` then
the corrected word as `KEYEVENTF_UNICODE` `SendInput` events (neither app does Unicode injection;
it is a 20-line addition to `send_input`). Mark injected events with a private `dwExtraInfo`
so the hook ignores our own keys (both apps already skip `LLKHF_INJECTED`). Keep the clipboard
round trip only for the translate hotkey (select sentence, copy, replace), and note its limit:
save/restore keeps text only, an image on the clipboard is lost.

### 2.6 Caret and "is a text field focused" — mostly new

The only thing either app does: `GetGUIThreadInfo(tid)` and test `hwndCaret` to tell "the app
with the keyboard is in a text field" (`M/src/kbhook.rs:52-57`). `GUITHREADINFO.rcCaret` +
`ClientToScreen(hwndCaret)` gives the caret rectangle for classic Win32 edits, Office and WPF.
Chromium/Electron (Discord, VS Code, browsers) and UWP expose no Win32 caret: use UI Automation
(`IUIAutomation` → focused element → `TextPattern2::GetCaretRange` → bounding rectangle;
feature `Win32_UI_Accessibility`), with the IME composition window position (`ImmGetCompositionWindow`)
as a last fallback. Neither app has UIA code; nothing to copy. WowHelper's `wow_in_front()` /
`find_wow_windows` (`W/src/ui/mod.rs:304-314`, `W/src/screen.rs`) show the foreground-window
checks and class/exe matching that a per-app allow/deny list needs.

### 2.7 BridgeControl HTTP client — copy Mosaic's `http.rs`

- `M/src/sys/http.rs` (224 lines, 2 tests): WinHTTP, blocking ("always call from a background
  thread", `:2`), `WinHttpCrackUrl`, one timeout for connect/send/receive, `Response { status,
  body }` with `ok()`, `text()`, `json()`, `error()` (reads OpenAI-style `error.message`),
  `get`, `post_json`, `post_form`, `urlencode`, `base64`/`base64_decode`. WinHTTP error codes
  mapped to words ("could not connect (is the server running?)", `:51-63`). Needs `serde_json`.
- `M/src/ai.rs`: `DEFAULT_ENDPOINT "http://127.0.0.1:18080/v1"` (`:18`), `GET /models` to list
  models (`:98-113`), `POST chat/completions` with a 180 s timeout (`:286`), `Bearer` only when a
  key is set (`:63-66`).
- `W/src/addons.rs:239-305` `post()`: a leaner POST, `WINHTTP_ACCESS_TYPE_NO_PROXY`, 2 s connect
  timeout, returns the body whatever the status. `W/src/voice.rs:26-31`: `API_URL
  http://127.0.0.1:18080/v1/chat/completions`, `MODEL "gpt-6-luna"`, `FAST` →
  `"service_tier":"priority"`, `EFFORT "medium"` → `"reasoning_effort"`, `TIMEOUT 30 s`;
  `request_body` (`:493`) always sends `"stream":false`; errors become "BridgeControl not
  running" (`:787`). `translate_messages` (`:483`) is a ready French→English prompt.

Neither app streams. Copy Mosaic's `http.rs` as is; take WowHelper's request shape (fast tier,
effort, 30 s) and its translate prompt; run it on a worker thread; show a toast on failure.

### 2.8 Secrets: `M/src/sys/secret.rs` (58 lines, 1 test) — copy if needed

DPAPI `CryptProtectData` / `CryptUnprotectData` with `CRYPTPROTECT_UI_FORBIDDEN`, base64 into
`settings.json`, current-user scope (`:1-2`). Used for Pinterest tokens (`M/src/actions.rs:1578`,
`M/src/pinterest.rs:112`). Surprising: Mosaic's AI `api_key` is stored in plain text in
`settings.json` (`M/src/ai.rs:42-43`; nothing calls `protect` on it). BridgeControl is local
and keyless, so WinAutocorrect may need no secret at all; if a key ever appears, copy this file
and protect it.

### 2.9 Settings persistence — copy Mosaic's design

Mosaic (`M/src/library/store.rs`): one `settings.json` under `%LOCALAPPDATA%\Mosaic`
(`data_dir()`, `:22-48`), serde structs with `#[serde(default)]` so old files load (`:131`),
`atomic_write` = temp file + `sync_data` + rename (`:56-74`), `Settings::load()` returns default
on any error (`:256-258`), `save()` hands the bytes to one writer thread that coalesces bursts
and falls back to a direct write (`:259-299`). Tests get a throwaway folder (`cfg!(test)`,
`:26-30`); an env var (`MOSAIC_DATA`) overrides the folder for A/B runs (`:31-35`). Memory note:
write the file without a BOM, or it loads empty.

WowHelper has no serde at all: every setting is a small line-based `.txt` beside the log
(`voice-settings.txt` `W/src/voice.rs:71-100`, `setup.txt` `W/src/setup.rs:237-247`,
`window-settings.txt` `W/src/ui/view.rs:2405-2419`), written with `std::fs::write`. Hand
editable, but one file per feature and no atomic writes.

For WinAutocorrect: `%LOCALAPPDATA%\WinAutocorrect\settings.json` via Mosaic's `store` pattern,
plus plain-text files the user may edit by hand: `words.txt` (preferred spellings and casing),
`protected.txt` (names never touched), `learned.txt`. Keep history/corpora as binary or SQLite
(`rusqlite 0.40.2` bundled is cached) if they grow.

### 2.10 Logging: `W/src/log.rs` (108 lines, 1 test) — copy

`%LOCALAPPDATA%\WowHelper\WowHelper.log` + stderr; each start rotates (`.1` … `.20`), a log past
8 MB rotates too (`:1-10`); `log!()` and `vlog!()` macros (`:78-86`); UTC `hh:mm:ss.mmm` stamps.
`init(verbose, fresh)`: a second instance appends instead of rotating (`:18-33`). Self-contained.
Mosaic's logger (`M/src/app.rs:2703-2733`) adds a session header with local time and
`[seconds since start]` prefixes, and `MOSAIC_DEBUG` for `log_dbg`; take the session header.

### 2.11 Crash and diagnostic reports

- `M/src/sys/diag.rs` (195 lines) — copy: `busy("what")` guard + a hang watchdog that, after 5 s
  on the UI thread, logs every thread's symbolised stack and writes a minidump (`:142-177`);
  `exit_watchdog` records then terminates a process that will not quit (`:179-195`);
  `--stacks <pid>` dumps another instance (`:60-76`). Features `Win32_System_Diagnostics_Debug`,
  `_ToolHelp`. Release profile uses `panic = "abort"` with line tables kept (`M/Cargo.toml`).
- `W/src/report.rs` (703 lines) — skip: zips logs + game files to a Discord webhook; the webhook
  is baked in at build time (`WOWHELPER_REPORT_HOOK`) or read from `report-hook.txt`. Keep the
  idea only: a tray item "Open log" (`W/src/tray.rs:208-211`) and a "Save report zip" button.

### 2.12 Single instance — copy

`CreateMutexW` named `Local\...`, `ERROR_ALREADY_EXISTS` means another instance. Mosaic brings
the existing window forward with `FindWindowW` + `SetForegroundWindow` and names the mutex after
the data dir (`M/src/main.rs:964-986`). WowHelper: `Local\WowHelper.single` (`W/src/tray.rs:231-237`);
`--quit` finds the tray window class and posts `WM_CLOSE` (`W/src/main.rs:769-777`); a second
plain start just wakes the running one and appends to its log (`:371-373`). Copy WowHelper's,
with `--quit` and a `--toggle` for scripts.

### 2.13 Hand-written NN inference — adapt the pattern

`W/src/node_net.rs` (header `:1-12`): "trained offline (`work\nn-lab\train.py`) … exported as
plain weights (`assets/node_net.bin`, 43 k of them), run here by hand: four 3 × 3 convolutions,
four max-pools, one linear layer. No crate." Weights `include_bytes!` (`:31`); a 4-byte magic
`NNL1` then layer sizes and `f32` arrays (`read_layers`, `:137`); `Net::forward` is plain loops
(`:197-212`); `read()` applies a softmax over the allowed classes and an `ACCEPT 0.9` threshold
(`:214`). "Off by default" behind a setting (`:7-9`). `W/src/nn_data.rs` records real inputs with
free labels, capped per day, only on the dev PC (`:1-21`, `root()` checks `C:\games\WowHelper\work`).
Training: `W/tools/nn-lab/*.py` (PyTorch on CPU), venv in `W/work/nn-lab`; scoreboard
`W/examples/node_net_eval.rs`; `docs/NN-LAB.md` explains the why first.

For prediction the same shape works: PyTorch offline → one flat weights file with a magic →
`include_bytes!` → hand-written forward (embedding lookup + GRU or a tiny transformer block are
matmuls and a few activations) → an `examples/predict_eval.rs` scoreboard → off by default until
it beats the n-gram baseline. Run it on the worker thread, never in the hook. See
`03-prediction-ml.md` for the model side.

### 2.14 Build scripts, releases, rollback

- Mosaic: `build-v3.bat -Notes "…"` (`M/../build-v3.bat`) → `scripts/publish-v3.ps1` (229
  lines): `cargo build --release` in `v3`, then `Add-Package` copies the exe + pdb + a
  `source.zip` (src, assets, Cargo.*, build.rs, README) into
  `releases/versions/<UTC yyyy-MM-dd_HH-mm-ssZ>_<sha256[0..8]>/` with `release.json` (id, sha256,
  pdb_sha256, bytes, notes, times) (`Add-Package`); the previously installed exe is archived
  first; if the exe is running it is renamed to `releases/in-use/<guid>/Mosaic.old.exe` and the
  new one takes the stable path (`Install-BesideRunning`), old copies cleaned on later publishes
  once Windows allows (`Clear-InUse`); `current.json` names the live release; `-Activate <id>`
  rolls back after hash checks (`Read-Package`); `-SkipBuild`, `-ImportExe`, `-ArchiveOnly`.
  Rules in `M/../releases/README.txt` ("Archives are immutable … No 'old', 'updated', 'final'
  or numbered-copy names"). `.gitignore` keeps `releases/versions`, `in-use`, `*.exe`, `*.pdb`
  out of git.
- WowHelper: `cargo build --offline --release`, the exe copied to the repo root; release zips by
  `work/release/make-release.sh` (`docs/RELEASE.md`); in-app self-update from GitHub releases
  (`W/src/addons.rs`, WinHTTP) that swaps the exe and relaunches `--tray --after-update`.
- App icon: Mosaic `build.rs` uses the `embed-resource` crate on `assets/app.rc` + `app.ico`
  (`M/build.rs:62-65`); WowHelper `build.rs:1-12` finds `rc.exe` under
  `C:\Program Files (x86)\Windows Kits\10\bin\<ver>\x64` and needs no crate ("if rc.exe is not
  found the exe simply has no icon").

Copy `publish-v3.ps1` as `scripts/publish.ps1`: change the app name, the `v3` sub-folder, the
source list and the process name (about ten lines). An always-running tray app needs exactly its
"rename the running exe, install beside it" trick. Add a `--quit` step before install (the
publisher "never closes the app for you", by design).

### 2.15 Lint policy, edition, formatting, profiles

- Mosaic `Cargo.toml`: "Lint policy, in one place. `cargo clippy --release --all-targets`
  should stay at zero warnings." `[lints.rust] unsafe_op_in_unsafe_fn = "warn"`;
  `[lints.clippy]` allows `type_complexity`, `needless_range_loop`, `too_many_arguments`,
  `large_enum_variant`, each with a one-line reason. WowHelper has no `[lints]` table.
- Edition: Mosaic 2024 (let-chains are used, e.g. `settings.rs:952`), WowHelper 2021. Use 2024.
- No `rustfmt.toml` in either; lines run long; the `ROWS` table is `#[rustfmt::skip]`
  (`settings.rs:162`). Do not run `cargo fmt` over copied files.
- Profiles (Mosaic): `release` opt 3, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`,
  `strip = false`, `debug = "line-tables-only"` (so the pdb symbolises hangs); `iter` inherits
  release without LTO, 16 codegen units, incremental ("fast iteration at near-release speed");
  `dev` opt 1 with dependencies at opt 3. WowHelper: release opt 3, lto true, cg 1. Copy Mosaic's.
- `~/.cargo/config.toml` limits every build to `jobs = 4` ("so the game keeps the rest").
- Tests: Mosaic 140 `#[test]` in-module; WowHelper 688 across `src`, `tests/` and `examples/`,
  helped by a lib + bin split (`W/Cargo.toml [lib]`, `[[bin]]`) and `#[cfg(windows)]` on every
  Win32 module in `W/src/lib.rs` so pure logic is testable anywhere. Test names are sentences
  (`every_option_that_resets_goes_back_to_its_default`, `rotation_keeps_the_last_twenty`).
  WowHelper's "pure parts (tested)" line in module headers (`report.rs:10`, `node_net.rs:11`)
  names what is covered. Do the same split.

### 2.16 Click-through overlay (ghost text): `W/src/overlay.rs` (717 lines) — adapt

The one piece the new app needs most and only WowHelper has. A thread of its own with a
message pump (`:1-4`, `Overlay::start` `:43-47`); windows created with
`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`,
`WS_POPUP` (`:104-118`); `WM_NCHITTEST → HTTRANSPARENT` so it never takes a click (`:94-99`);
a premultiplied BGRA `CreateDIBSection` drawn in software (`:125-150`, `:155-190`);
`UpdateLayeredWindow(... ULW_ALPHA)` to show, `SW_SHOWNOACTIVATE` + `SetWindowPos(HWND_TOPMOST,
SWP_NOACTIVATE)` (`:192-205`); a move is a position-only update, a redraw only when content
changes (`:4`, `:193`). The card variant renders text with GDI into a mask and composes it
(`:270+`). Messages to the thread: `Show / Hide / Card / CardHide` over `mpsc` (`:21-32`).

Adapt into `overlay.rs`: one window, `DrawTextW` in Segoe UI at the caret's height in TEXT3
(ghost) placed at the caret rectangle from 2.6, shown/hidden by the engine, never painted on a
timer. Mosaic has the related helpers `raise_no_focus`, `send_to_back`, `is_unobscured`
(`M/src/sys/mod.rs:32-125`) and a `WS_EX_NOREDIRECTIONBITMAP` drag window
(`M/src/board/win.rs:899`).

### 2.17 Other small helpers worth lifting

- `M/src/sys/shell.rs:730-760` `boost_ui_thread`, `set_efficiency_mode_off` (process power
  throttling). For WinAutocorrect do the opposite for the process but keep the hook thread at
  normal priority: never let EcoQoS slow the hook.
- `M/src/sys/mod.rs:184-197` `set_app_id` (own taskbar group), `:127-182` DPI subclass.
- `W/src/ui/mod.rs:316-323` `no_activate` (toolwindow + noactivate on a winit window): for a
  settings window that must not steal focus from the field being typed in.
- `M/src/sys/kbhook.rs:24-33` `cursor_over_main`; `W/src/screen.rs` window class / exe matching.

## 3. Crates, versions and the offline question

### 3.1 Is this PC offline?

No. `C:\Users\miche\.cargo\config.toml` contains only `[build] jobs = 4`. There is no
`net.offline`, no vendored sources, no mirror. Cargo is online by default; WowHelper's README
(`:52-57`) passes `--offline` by hand ("Rust stable, MSVC, offline … `cargo test --offline`"),
and its `Cargo.toml` comments say the crates are "already in the offline cargo cache". So:
anything in the cache builds with `--offline`; a new crate needs one online `cargo fetch`.
Toolchain: rustc 1.99.0, cargo 1.99.0 (2026-09).

### 3.2 What is in the local registry cache (293 crates)

`C:\Users\miche\.cargo\registry\cache\index.crates.io-1949cf8c6b5b557f\`. Of use to the new app:

| Need | Cached |
|---|---|
| UI | `egui 0.36.2`, `egui-winit 0.36.2`, `epaint 0.36.2`, `emath`, `ecolor`, `epaint_default_fonts 0.36.2`, `winit 0.30.13`, `raw-window-handle 0.6.2`, `arboard 3.6.1/3.7.0`, `clipboard-win 5.4.x`, `accesskit 0.24.1` |
| Windows | `windows 0.62.2`, `windows-core 0.62.2`, `windows-sys 0.52/0.59/0.60/0.61`, `windows-strings`, `windows-result`, `winreg 0.55.0`, `embed-resource 3.0.11` |
| Data | `serde 1.0.229`, `serde_derive`, `serde_json 1.0.151`, `toml 0.8.23 / 1.1.6`, `rusqlite 0.40.2` (+ `libsqlite3-sys 0.38.2` bundled), `memmap2 0.9.11`, `zstd 0.14.0`, `miniz_oxide 0.8.9/0.9.1` |
| Text | `unicode-segmentation 1.13.3`, `unicode-general-category 1.1.0`, `memchr 2.8.3`, `smol_str 0.2.2`, `skrifa 0.44.0` / `read-fonts 0.41.0` (font outlines), `harfrust 0.12.0` |
| Threads / misc | `parking_lot 0.12.5`, `crossbeam-channel 0.5.17`, `rayon 1.12.0`, `mimalloc 0.1.52`, `log 0.4.x`, `chrono 0.4.45`, `uuid 1.x`, `url 2.5.8`, `png 0.18.1` |

Not cached (would need one online fetch, or hand-writing): `unicode-normalization` (accent
folding; a 40-entry French table does the job without it), `strsim`/`levenshtein` (a 30-line
Damerau-Levenshtein is enough), `fst`/`hashbrown`-based tries (hashbrown is cached), `windows`
feature `Win32_UI_Accessibility` (features are in the same `windows 0.62.2` crate: no fetch).
Nothing async (`tokio`, `reqwest`) is cached and nothing is needed: WinHTTP on a thread.

### 3.3 Cargo.toml skeleton

```toml
[package]
name = "winautocorrect"
version = "0.1.0"
edition = "2024"
build = "build.rs"
publish = false

[lib]
name = "winautocorrect"
path = "src/lib.rs"

[[bin]]
name = "WinAutocorrect"
path = "src/main.rs"

[dependencies]
# the window: the same UI stack as Mosaic and WowHelper (in the cargo cache)
egui = { version = "0.36.2", default-features = false, features = ["default_fonts"] }
egui-winit = { version = "0.36.2", default-features = false, features = ["clipboard", "links"] }
winit = { version = "0.30.13", default-features = false, features = ["rwh_06"] }
raw-window-handle = "0.6"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
parking_lot = "0.12"            # (or std::sync; Mosaic's hotkey.rs uses it)
crossbeam-channel = "0.5"       # (same)
unicode-segmentation = "1.13"   # word and grapheme boundaries, EN/FR
# later, if history outgrows flat files: rusqlite = { version = "0.40", features = ["bundled"] }

[dependencies.windows]
version = "0.62"
features = [
  "Win32_Foundation", "Win32_System_LibraryLoader", "Win32_System_Threading",
  "Win32_System_Registry",                       # Run key (autostart)
  "Win32_UI_WindowsAndMessaging", "Win32_UI_Input_KeyboardAndMouse",  # hook, SendInput, hotkeys
  "Win32_UI_Input_Ime",                          # composition window fallback for the caret
  "Win32_UI_Accessibility",                      # UI Automation caret (new; neither app has it)
  "Win32_UI_Shell", "Win32_UI_Shell_PropertiesSystem", "Win32_UI_HiDpi", "Win32_UI_Controls",
  "Win32_Graphics_Gdi", "Win32_Graphics_Dwm",
  "Win32_Graphics_Direct3D", "Win32_Graphics_Direct3D11", "Win32_Graphics_Direct3D_Fxc",
  "Win32_Graphics_Dxgi", "Win32_Graphics_Dxgi_Common",
  "Win32_System_DataExchange", "Win32_System_Memory",   # clipboard (translate path only)
  "Win32_System_Com", "Win32_System_Variant",           # UIA is COM
  "Win32_Networking_WinHttp",                           # BridgeControl
  "Win32_Storage_FileSystem", "Win32_System_IO", "Win32_System_SystemInformation", "Win32_System_Console",
  "Win32_System_Diagnostics_Debug", "Win32_System_Diagnostics_ToolHelp",  # diag.rs
  "Win32_Security",
  # "Win32_Security_Cryptography",  # only if a secret ever needs DPAPI (secret.rs)
]

[dependencies.windows-core]
version = "0.62"

[build-dependencies]
embed-resource = "3"
windows = { version = "0.62", features = ["Win32_Graphics_Direct3D", "Win32_Graphics_Direct3D_Fxc"] }

# Lint policy, in one place (Mosaic's). `cargo clippy --release --all-targets` stays at zero warnings.
[lints.rust]
unsafe_op_in_unsafe_fn = "warn"

[lints.clippy]
type_complexity = "allow"
too_many_arguments = "allow"
large_enum_variant = "allow"

[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
panic = "abort"
strip = false
debug = "line-tables-only"

[profile.iter]
inherits = "release"
lto = "off"
codegen-units = 16
incremental = true

[profile.dev]
opt-level = 1
[profile.dev.package."*"]
opt-level = 3
```

Things the new app needs that neither reference app has: UI Automation for the caret
(`Win32_UI_Accessibility`), `KEYEVENTF_UNICODE` injection, `ToUnicodeEx` + `GetKeyboardLayout`
per foreground thread (EN/FR layouts), a hook-safe word buffer, a Run-key autostart, a
TaskbarCreated handler, and a layered-window text overlay driven by the caret.

## 4. Suggested source layout

In the style of both apps: a lib with pure modules first and `#[cfg(windows)]` layers after,
`main.rs` for flags only, `sys/` for Win32, `ui/` for egui.

```
src/
  main.rs          Entry: flags (--tray, --quit, --toggle, --translate-test "…"), single instance, ui::run.
  lib.rs           Module list: pure modules, then #[cfg(windows)] ones (WowHelper's split).
  log.rs           WowHelper's logger: %LOCALAPPDATA%\WinAutocorrect\WinAutocorrect.log, 20 kept.
  settings.rs      serde Settings with #[serde(default)], data_dir(), atomic_write, writer thread (Mosaic's store).
  words.rs         The user's word lists as text files: preferred spellings, protected names, learned reverts.
  engine/
    mod.rs         The keystroke path: a typed-word buffer fed by the hook, decisions in microseconds.
    buffer.rs      What was typed in the focused field since the last boundary; word and sentence edges.
    correct.rs     Typos, capitals, accents: candidates and the one rule set that picks or declines.
    dict.rs        EN and FR lexicons (compact, embedded), lookup and frequency.
    lang.rs        Which language a word or sentence is in (both at once allowed).
    learn.rs       A correction reverted twice stops; casing and spellings remembered.
    context.rs     Words visible in the active window (title, UIA text) that protect names.
    predict.rs     Ghost text: n-gram baseline from history, the net when it is better.
  net/
    weights.rs     The weights file (magic + f32 arrays), include_bytes! (node_net.rs's loader).
    model.rs       The hand-written forward pass. No crate.
  bridge.rs        BridgeControl: translate a sentence (Mosaic's http.rs + WowHelper's request shape).
  sys/
    mod.rs         hwnd_of, dark_title_bar, keep_rect_on_dpi_change, no_activate, set_app_id.
    hook.rs        WH_KEYBOARD_LL on its own thread; ToUnicodeEx; events to the engine over a channel.
    inject.rs      SendInput: Backspace runs and KEYEVENTF_UNICODE text, tagged so the hook ignores them.
    caret.rs       Caret rectangle: GetGUIThreadInfo, then UI Automation, then the IME window.
    hotkey.rs      Mosaic's: RegisterHotKey thread, parse, capture, error.
    http.rs        Mosaic's WinHTTP client.
    clip.rs        WowHelper's clipboard text get/set/wait (translate path only).
    autostart.rs   The HKCU Run key, on and off.
    single.rs      One instance; --quit and --toggle reach the running one.
    diag.rs        Mosaic's hang watchdog and minidump.
  overlay.rs       The ghost-text window: layered, click-through, no focus (WowHelper's overlay.rs).
  tray.rs          WowHelper's tray: icon per state (on, off, translating), menu Open / Pause / Log / Quit.
  icon.rs          The app icon drawn in code at any size (tray looks, app.ico via --make-icon).
  ui/
    mod.rs         The winit loop: tray + window, 0 frames when idle, user events from workers.
    gfx.rs         egui → D3D11 (WowHelper's), shaders from build.rs.
    theme.rs       Mosaic's tokens and fonts + WowHelper's widgets and type-scale consts.
    settings.rs    Pages, ROWS, cards, search, reset dots, live apply (Mosaic's, trimmed).
    pages.rs       Non-option pages: the word lists, the log, a "what it did lately" tape.
    toasts.rs      Mosaic's toasts.
docs/              One UPPERCASE-KEBAB.md per feature (ENGINE.md, PREDICTION.md, OVERLAY.md, RELEASE.md), research/.
tools/             Python: corpus building, training, evaluation (WowHelper's tools/nn-lab shape).
assets/            app.ico, app.rc, icon64.png, icon256.png, lexicons, weights.
scripts/publish.ps1, build.bat, releases/README.txt   (Mosaic's release scheme, renamed)
tests/, examples/  Pure-logic tests and scoreboards (examples/predict_eval.rs).
```

## 5. Documentation conventions

- **README**: short. Mosaic's root README is ten lines: what it is, Run, Data, Build, links
  (`H:\MKOProjects\Mosaic\README.md`); `v3/README.md` is one screen with Run / Use (a key table) /
  Data / Build / More. WowHelper's is longer but the same shape: a feature list with one link
  each to `docs/*.md`, Install, Use, Checks (command lines), Build. Commit `4fe4415` "README of one
  screen, the long one moved to docs/GUIDE.md" is the rule.
- **docs/**: one `UPPERCASE-KEBAB.md` per feature or decision (Mosaic: `ARCHITECTURE`, `GUIDE`,
  `ROADMAP`, `UI-PHILOSOPHY`, `FABLE-PLAN`; WowHelper: 27 files such as `VOICE.md`,
  `NN-LAB.md`, `RELEASE.md`, `REPORTS.md`, `IDEAS.md`). A doc opens with what and why, then
  tables (what / where / why), measured numbers where a choice was measured
  (`ARCHITECTURE.md:16-21`, `FABLE-PLAN.md:17-24`), and status marks `[built]` / `[next]` in plans.
  Code points back at its doc (`//! … (docs/VOICE.md)`), docs point at code (`src/report.rs`).
- **CHANGELOG.md**: WowHelper only. `## Unreleased` then bullets, each led by a bold phrase, naming
  the doc and the source file, saying "off by default" when it is, and what older versions do.
  Mosaic records notes in `release.json` per published build instead. Keep a CHANGELOG.
- **Module headers**: `//!` in plain English, two to ten lines: what the module is, the one rule
  it follows, what is tested ("Pure parts (tested): …"), where the doc is. Examples:
  `M/src/sys/kbhook.rs:1-8`, `W/src/log.rs:1-2`, `W/src/node_net.rs:1-12`.
- **Comments**: say why, not what, in lowercase parentheticals and full sentences: "(a frame per
  move pixel, each waiting for the display, made dragging the window sticky)"
  (`M/src/main.rs:281-282`); "the stamp moves only on a good read: a file caught mid-write is read
  again next time" (`W/src/bridge.rs:63`). Doc comments on consts and fields are one line each.
- **UI wording**: "few words everywhere" (commit `3f6d926`); labels do the work, a description
  only when it adds something, one sentence (`settings.rs:160-161`); errors in words, not codes
  ("could not connect (is the server running?)", `http.rs:57`; "BridgeControl not running").
- **Commits**: `Area: what changed` in sentence case, no trailing period ("Strip: read only the
  compact line, 1 px cells"; "Fable: one settings window in the family design (Dailies)");
  feature branches `claude/<topic>` merged with a "Merge branch" commit naming the pieces.
- **Tests as sentences**, in the module (`#[cfg(test)] mod tests`) for pure code, `tests/` for
  end-to-end (`W/tests/fresh_pc.rs:1-3` describes the scenario in its header).

## 6. Surprises worth knowing

- Dailies and TOOLS.md are not on this PC (section 0).
- Cargo is online here; "offline" is a flag WowHelper passes by hand (3.1).
- Neither app starts with Windows today; `--tray` exists but nothing registers it (2.2).
- Neither app reads a caret position or uses UI Automation; the overlay (2.16) and the hook
  (2.4) exist, the piece between them is new (2.6).
- Neither app streams HTTP; both block on a worker thread with WinHTTP (2.7).
- Mosaic's AI API key is plain text in `settings.json` although `secret.rs` exists (2.8).
- WowHelper repaints twice a second while its window is open and runs a 500 ms tray timer; Mosaic
  is the model for true idle (1.6).
- WowHelper has no serde: all its settings are hand-parsed `.txt` files (2.9).
- WowHelper's `gfx.rs` compiles HLSL at every start; Mosaic compiles it in `build.rs` (1.5).
- `~/.cargo/config.toml` caps builds at 4 jobs so the game keeps the other cores (2.15).
