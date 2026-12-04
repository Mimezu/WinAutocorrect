# keys spike run `matrix` (target window in a separate process), 2026-12-04 02:53:27

Installed layouts: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009. Foreground before: hwnd 0x33003e, class "Chrome_WidgetWin_1", thread 2220, process claude.exe (pid 12664) with layout 0xf0010409. Test window thread layout: 0xf0010409.

## Dead-key matrix: US-International (separate process) (HKL 0xf0010409)

Layout learned in 5.8 ms: 5 dead keys, 56 compositions, 150 typeable chars
Dead keys: `^`=Shift+6 ```=` `~`=Shift+` `'`=' `"`=Shift+'
Dead key followed by dead key (flag 0, kernel): `"`+`"`→ret 2 """", `"`+`'`→ret 2 ""'", `"`+`^`→ret 2 ""^", `"`+```→ret 2 ""`", `"`+`~`→ret 2 ""~", `'`+`"`→ret 2 "'"", `'`+`'`→ret 2 "''", `'`+`^`→ret 2 "'^", `'`+```→ret 2 "'`", `'`+`~`→ret 2 "'~", `^`+`"`→ret 2 "^"", `^`+`'`→ret 2 "^'", `^`+`^`→ret 2 "^^", `^`+```→ret 2 "^`", `^`+`~`→ret 2 "^~", ```+`"`→ret 2 "`"", ```+`'`→ret 2 "`'", ```+`^`→ret 2 "`^", ```+```→ret 2 "``", ```+`~`→ret 2 "`~", `~`+`"`→ret 2 "~"", `~`+`'`→ret 2 "~'", `~`+`^`→ret 2 "~^", `~`+```→ret 2 "~`", `~`+`~`→ret 2 "~~"
Layout table vs the note's NFC rule: 17 differences: `"`+Y: layout emits both chars, NFC would give Ÿ; `'`+C: layout Ç vs NFC Ć; `'`+N: layout emits both chars, NFC would give Ń; `'`+c: layout ç vs NFC ć; `'`+n: layout emits both chars, NFC would give ń; `^`+C: layout emits both chars, NFC would give Ĉ; `^`+Y: layout emits both chars, NFC would give Ŷ; `^`+c: layout emits both chars, NFC would give ĉ; `^`+y: layout emits both chars, NFC would give ŷ; `~`+E: layout emits both chars, NFC would give Ẽ; `~`+I: layout emits both chars, NFC would give Ĩ; `~`+U: layout emits both chars, NFC would give Ũ; `~`+Y: layout emits both chars, NFC would give Ỹ; `~`+e: layout emits both chars, NFC would give ẽ; `~`+i: layout emits both chars, NFC would give ĩ; `~`+u: layout emits both chars, NFC would give ũ; `~`+y: layout emits both chars, NFC would give ỹ
127 cases × 3 hook modes

mode 0 (hook off): 127 cases loaded from an earlier run

**Stopped during the matrix: foreground window is not ours (hwnd 0x33003e, class "Chrome_WidgetWin_1", thread 2220, process claude.exe (pid 12664)): run stopped** (cases done per mode: off 127, 0x4 9, flag 0 0). Finished modes are saved; rerun to continue.


**RUN STOPPED: foreground window is not ours (hwnd 0x33003e, class "Chrome_WidgetWin_1", thread 2220, process claude.exe (pid 12664)): run stopped** — rerun the same command to continue; finished parts are kept.

## Hook callback timing (QueryPerformanceCounter, this run)

- all callbacks: n=60 p50=2.8µs p90=8.3µs p99=40.6µs p99.9=40.6µs max=40.5µs mean=5.5µs
- callbacks that decoded (ToUnicodeEx inside): n=19 p50=7.0µs p90=22.6µs p99=40.6µs p99.9=40.6µs max=40.5µs mean=11.4µs
- the ToUnicodeEx call alone, flag 0x4: n=19 p50=3.5µs p90=20.1µs p99=37.7µs p99.9=37.7µs max=37.6µs mean=8.2µs
- the ToUnicodeEx call alone, flag 0: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- counters: callbacks 60, swallowed 0, held 0, ours seen 0; foreground-settle waits before SendInput: 1

## Layout check

Installed layouts after: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009 (unchanged). Foreground layout after: 0xf0010409 (unchanged).
