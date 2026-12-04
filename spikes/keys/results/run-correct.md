# keys spike run `correct` (target window in this process), 2026-12-03 23:00:41

Installed layouts: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009. Foreground before: hwnd 0x37ff0c60, class "waApplication Window", thread 9084, process Wow.exe (pid 31496) with layout 0xf0010409. Test window thread layout: 0xf0010409.

## Correction with hold-and-replay: 200 trials of "teh cat "

200 trials loaded from earlier runs.
Pass: 200/200 (100.0%)
  gaps 8–20 ms: 160/160
  gaps 5 ms burst: 40/40
Hold duration (boundary seen by hook → hold released): p50 6346 µs, p90 8796 µs, p99 10460 µs, max 11075 µs
Engine wake-up (hook → engine thread): p50 9 µs, p99 68 µs, max 644 µs
The correction's SendInput call (14 events: 3× Backspace down/up + "the " as Unicode): p50 6155 µs, p99 9705 µs, max 10820 µs
Keys held during the correction: 0 ×169, 2 ×31
Late held keys this run (replayed after the hold ended): 0

## Hook callback timing (QueryPerformanceCounter, this run)

- all callbacks: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- callbacks that decoded (ToUnicodeEx inside): n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- the ToUnicodeEx call alone, flag 0x4: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- the ToUnicodeEx call alone, flag 0: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- counters: callbacks 0, swallowed 0, held 0, ours seen 0; foreground-settle waits before SendInput: 0

## Layout check

Installed layouts after: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009 (unchanged). Foreground layout after: 0xf0010409 (unchanged).
