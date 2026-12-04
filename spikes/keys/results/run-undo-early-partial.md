# keys spike run `undo` (target window in this process), early hold release, 2026-12-03 23:02:37

Installed layouts: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009. Foreground before: hwnd 0x37ff0c60, class "waApplication Window", thread 9084, process Wow.exe (pid 31496) with layout 0xf0010409. Test window thread layout: 0xf0010409.

## Backspace undo: 50 trials of "teh " + Backspace

Pass: 8/8 so far. Undo hold: p50 90 µs, p99 468 µs, max 468 µs

**RUN STOPPED: foreground window is not ours (hwnd 0x37ff0c60, class "waApplication Window", thread 9084, process Wow.exe (pid 31496)): run stopped** — rerun the same command to continue; finished parts are kept.

## Hook callback timing (QueryPerformanceCounter, this run)

- all callbacks: n=320 p50=0.4µs p90=3.7µs p99=104.2µs p99.9=119.6µs max=119.5µs mean=3.7µs
- callbacks that decoded (ToUnicodeEx inside): n=24 p50=7.2µs p90=110.5µs p99=119.6µs p99.9=119.6µs max=119.5µs mean=40.9µs
- the ToUnicodeEx call alone, flag 0x4: n=24 p50=3.2µs p90=105.4µs p99=114.9µs p99.9=114.9µs max=114.8µs mean=36.8µs
- the ToUnicodeEx call alone, flag 0: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- counters: callbacks 320, swallowed 32, held 0, ours seen 240; foreground-settle waits before SendInput: 1

## Layout check

Installed layouts after: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009 (unchanged). Foreground layout after: 0xf0010409 (unchanged).
