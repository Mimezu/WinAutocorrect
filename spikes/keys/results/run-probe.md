# keys spike run `probe` (target window in this process), 2026-12-03 22:56:36

Installed layouts: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009. Foreground before: hwnd 0x33003e, class "Chrome_WidgetWin_1", thread 2220, process claude.exe (pid 12664) with layout 0xf0010409. Test window thread layout: 0xf0010409.

## SendInput call duration (marked key-ups of an unassigned VK; nothing typed)

| events per call | our hook off: p50 / max | our hook on (decode 0x4): p50 / max | per event (hook on) |
|---|---|---|---|
| 1 | 119 µs / 344 µs | 201 µs / 290 µs | 201 µs |
| 2 | 456 µs / 1504 µs | 664 µs / 1512 µs | 332 µs |
| 4 | 973 µs / 1539 µs | 1196 µs / 1765 µs | 299 µs |
| 8 | 2106 µs / 3782 µs | 2844 µs / 3739 µs | 355 µs |
| 16 | 4704 µs / 6105 µs | 5716 µs / 7826 µs | 357 µs |
| 32 | 9624 µs / 14447 µs | 12531 µs / 16097 µs | 392 µs |

The correction payload itself (3× Backspace down/up + "the " as 8 Unicode events = 14 events, hook on): p50 5916 µs, max 7180 µs. "the " alone (8 Unicode events): p50 2390 µs, max 3801 µs.

## Hook-loss detection

Probe (key-up of unassigned VK 0xE8, dwExtraInfo marker) with the hook installed: seen 20/20; SendInput → hook callback latency p50 39 µs, max 854 µs; EDIT text after 20 probes: "∅" (types nothing, good)
Probe as key-down + key-up: seen true, EDIT text "∅"
UnhookWindowsHookEx: ok in 1.9 ms
Probe with the hook removed: not seen within 150 ms → a missing probe detects a lost hook
Re-install: ok in 2.3 ms; probe after re-install: seen

Slow-callback strikes: HKCU\Control Panel\Desktop\LowLevelHooksTimeout = not set (OS default). Each strike: the callback sleeps 1100 ms on a marked probe key (only that key is delayed; nobody is typing).
  strike 1: callback ran (slept); hook alive
  strike 2: callback ran (slept); hook alive
  strike 3: callback ran (slept); hook alive
  strike 4: callback ran (slept); hook alive
  strike 5: callback ran (slept); hook alive
  strike 6: callback ran (slept); hook alive
  strike 7: callback ran (slept); hook alive
  strike 8: callback ran (slept); hook alive
  strike 9: callback ran (slept); hook alive
  strike 10: callback ran (slept); hook alive
  strike 11: callback ran (slept); hook alive
  strike 12: callback ran (slept); hook alive
Hook still installed after 12 slow callbacks of 1100 ms (not removed).
After the strikes: UnhookWindowsHookEx ok, SetWindowsHookEx ok, probe seen

## Hook callback timing (QueryPerformanceCounter, this run)

- all callbacks: n=1056 p50=2.6µs p90=3.5µs p99=11.0µs p99.9=37.4µs max=49.3µs mean=2.9µs
- callbacks that decoded (ToUnicodeEx inside): n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- the ToUnicodeEx call alone, flag 0x4: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- the ToUnicodeEx call alone, flag 0: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- counters: callbacks 1068, swallowed 0, held 0, ours seen 264; foreground-settle waits before SendInput: 0

## Layout check

Installed layouts after: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009 (unchanged). Foreground layout after: 0xf0010409 (unchanged).
