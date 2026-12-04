# keys spike run `correct` (target window in this process), early hold release, 2026-12-03 23:02:06

Installed layouts: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009. Foreground before: hwnd 0x37ff0c60, class "waApplication Window", thread 9084, process Wow.exe (pid 31496) with layout 0xf0010409. Test window thread layout: 0xf0010409.

## Correction with hold-and-replay: 200 trials of "teh cat "

Early hold release ON: the hook clears HOLDING when it sees the first event of our own SendInput, if no real key was held until then.
FAIL trial 14 (gaps 5–5 ms): app text "thec␠at␠", decoded "the␠cat␠", corrections 1, aborts 0
        276.5 µs  Real      vk 54 down t
       1265.8 µs  Real      vk 54 up   ∅
       7056.8 µs  Real      vk 45 down e
       7265.6 µs  Real      vk 45 up   ∅
      13509.9 µs  Real      vk 48 down h
      13685.9 µs  Real      vk 48 up   ∅
      19499.6 µs  Boundary  vk 20 down correct␠teh→the
      19545.7 µs  Boundary  vk 20 up   ∅
      19602.7 µs  Ours      vk 08 down ∅
      19751.8 µs  Ours      vk 08 up   ∅
      20180.0 µs  Ours      vk 08 down ∅
      20574.7 µs  Ours      vk 08 up   ∅
      20998.5 µs  Ours      vk 08 down ∅
      21416.3 µs  Ours      vk 08 up   ∅
      21883.7 µs  Ours      vk E7 down ∅
      22184.6 µs  Ours      vk E7 up   ∅
      22776.5 µs  Ours      vk E7 down ∅
      23557.9 µs  Ours      vk E7 up   ∅
      24408.3 µs  Ours      vk E7 down ∅
      24713.9 µs  Ours      vk E7 up   ∅
      25147.5 µs  Ours      vk E7 down ∅
      25178.9 µs  Real      vk 43 down c
      25571.2 µs  Real      vk 43 up   ∅
      25622.1 µs  Ours      vk E7 up   ∅
      31200.8 µs  Real      vk 41 down a
      31601.1 µs  Real      vk 41 up   ∅
      37181.5 µs  Real      vk 54 down t
      37506.3 µs  Real      vk 54 up   ∅
      43615.6 µs  Real      vk 20 down ␠
      44692.8 µs  Real      vk 20 up   ∅
FAIL trial 44 (gaps 5–5 ms): app text "thec␠at␠", decoded "the␠cat␠", corrections 1, aborts 0
        246.4 µs  Real      vk 54 down t
       1082.2 µs  Real      vk 54 up   ∅
       7741.4 µs  Real      vk 45 down e
       8017.5 µs  Real      vk 45 up   ∅
      14118.7 µs  Real      vk 48 down h
      14280.1 µs  Real      vk 48 up   ∅
      19630.5 µs  Boundary  vk 20 down correct␠teh→the
      19669.1 µs  Boundary  vk 20 up   ∅
      19716.1 µs  Ours      vk 08 down ∅
      19856.0 µs  Ours      vk 08 up   ∅
      20277.2 µs  Ours      vk 08 down ∅
      20667.7 µs  Ours      vk 08 up   ∅
      20993.8 µs  Ours      vk 08 down ∅
      21303.3 µs  Ours      vk 08 up   ∅
      21767.0 µs  Ours      vk E7 down ∅
      21983.9 µs  Ours      vk E7 up   ∅
      22928.2 µs  Ours      vk E7 down ∅
      24472.8 µs  Ours      vk E7 up   ∅
      25630.8 µs  Real      vk 43 down c
      25833.3 µs  Ours      vk E7 down ∅
      26309.9 µs  Ours      vk E7 up   ∅
      26415.0 µs  Real      vk 43 up   ∅
      27261.1 µs  Ours      vk E7 down ∅
      27681.4 µs  Ours      vk E7 up   ∅
      32766.0 µs  Real      vk 41 down a
      33164.6 µs  Real      vk 41 up   ∅
      38944.4 µs  Real      vk 54 down t
      39700.4 µs  Real      vk 54 up   ∅
      46879.2 µs  Real      vk 20 down ␠
      47142.7 µs  Real      vk 20 up   ∅
FAIL trial 59 (gaps 5–5 ms): app text "thce␠at␠", decoded "the␠cat␠", corrections 1, aborts 0
        300.5 µs  Real      vk 54 down t
       1389.3 µs  Real      vk 54 up   ∅
       7984.3 µs  Real      vk 45 down e
       8172.8 µs  Real      vk 45 up   ∅
      13979.6 µs  Real      vk 48 down h
      14160.0 µs  Real      vk 48 up   ∅
      19492.4 µs  Boundary  vk 20 down correct␠teh→the
      19526.4 µs  Boundary  vk 20 up   ∅
      19578.7 µs  Ours      vk 08 down ∅
      19716.5 µs  Ours      vk 08 up   ∅
      20157.5 µs  Ours      vk 08 down ∅
      20700.1 µs  Ours      vk 08 up   ∅
      21284.0 µs  Ours      vk 08 down ∅
      21772.0 µs  Ours      vk 08 up   ∅
      22341.0 µs  Ours      vk E7 down ∅
      22615.5 µs  Ours      vk E7 up   ∅
      23385.8 µs  Ours      vk E7 down ∅
      23736.0 µs  Ours      vk E7 up   ∅
      24765.1 µs  Ours      vk E7 down ∅
      24886.3 µs  Real      vk 43 down c
      25517.3 µs  Real      vk 43 up   ∅
      25672.6 µs  Ours      vk E7 up   ∅
      26015.8 µs  Ours      vk E7 down ∅
      26418.4 µs  Ours      vk E7 up   ∅
      31609.5 µs  Real      vk 41 down a
      32275.1 µs  Real      vk 41 up   ∅
      39152.5 µs  Real      vk 54 down t
      39890.2 µs  Real      vk 54 up   ∅
      46288.0 µs  Real      vk 20 down ␠
      46901.4 µs  Real      vk 20 up   ∅
FAIL trial 74 (gaps 5–5 ms): app text "thec␠at␠", decoded "the␠cat␠", corrections 1, aborts 0
        245.0 µs  Real      vk 54 down t
       1357.5 µs  Real      vk 54 up   ∅
       7899.6 µs  Real      vk 45 down e
       8180.8 µs  Real      vk 45 up   ∅
      13860.7 µs  Real      vk 48 down h
      14064.0 µs  Real      vk 48 up   ∅
      20388.7 µs  Boundary  vk 20 down correct␠teh→the
      20475.1 µs  Boundary  vk 20 up   ∅
      20639.4 µs  Ours      vk 08 down ∅
      21138.0 µs  Ours      vk 08 up   ∅
      21497.8 µs  Ours      vk 08 down ∅
      21886.6 µs  Ours      vk 08 up   ∅
      22327.6 µs  Ours      vk 08 down ∅
      22660.2 µs  Ours      vk 08 up   ∅
      23034.3 µs  Ours      vk E7 down ∅
      23371.8 µs  Ours      vk E7 up   ∅
      23557.8 µs  Ours      vk E7 down ∅
      25099.7 µs  Ours      vk E7 up   ∅
      25935.6 µs  Real      vk 43 down c
      26090.4 µs  Ours      vk E7 down ∅
      26529.6 µs  Ours      vk E7 up   ∅
      26581.0 µs  Real      vk 43 up   ∅
      27050.3 µs  Ours      vk E7 down ∅
      27427.1 µs  Ours      vk E7 up   ∅
      33003.4 µs  Real      vk 41 down a
      33981.7 µs  Real      vk 41 up   ∅
      39978.1 µs  Real      vk 54 down t
      40430.7 µs  Real      vk 54 up   ∅
      46313.0 µs  Real      vk 20 down ␠
      47237.0 µs  Real      vk 20 up   ∅
FAIL trial 79 (gaps 5–5 ms): app text "thec␠at␠", decoded "the␠cat␠", corrections 1, aborts 0
        194.6 µs  Real      vk 54 down t
       1013.8 µs  Real      vk 54 up   ∅
      10613.0 µs  Real      vk 45 down e
      10798.3 µs  Real      vk 45 up   ∅
      16814.2 µs  Real      vk 48 down h
      17008.3 µs  Real      vk 48 up   ∅
      22884.1 µs  Boundary  vk 20 down correct␠teh→the
      22953.4 µs  Boundary  vk 20 up   ∅
      23045.7 µs  Ours      vk 08 down ∅
      23234.7 µs  Ours      vk 08 up   ∅
      23774.4 µs  Ours      vk 08 down ∅
      24177.6 µs  Ours      vk 08 up   ∅
      24486.9 µs  Ours      vk 08 down ∅
      24870.8 µs  Ours      vk 08 up   ∅
      25244.5 µs  Ours      vk E7 down ∅
      25494.6 µs  Ours      vk E7 up   ∅
      26160.5 µs  Ours      vk E7 down ∅
      27151.7 µs  Ours      vk E7 up   ∅
      27682.6 µs  Ours      vk E7 down ∅
      27892.7 µs  Ours      vk E7 up   ∅
      28179.3 µs  Ours      vk E7 down ∅
      28250.8 µs  Real      vk 43 down c
      28554.9 µs  Real      vk 43 up   ∅
      28639.6 µs  Ours      vk E7 up   ∅
      34954.7 µs  Real      vk 41 down a
      35497.3 µs  Real      vk 41 up   ∅
      42324.8 µs  Real      vk 54 down t
      42763.3 µs  Real      vk 54 up   ∅
      48656.9 µs  Real      vk 20 down ␠
      49159.8 µs  Real      vk 20 up   ∅
FAIL trial 114 (gaps 5–5 ms): app text "thec␠at␠", decoded "the␠cat␠", corrections 1, aborts 0
        222.9 µs  Real      vk 54 down t
       1745.0 µs  Real      vk 54 up   ∅
       8136.1 µs  Real      vk 45 down e
       8294.2 µs  Real      vk 45 up   ∅
      14135.0 µs  Real      vk 48 down h
      14305.6 µs  Real      vk 48 up   ∅
      20140.7 µs  Boundary  vk 20 down correct␠teh→the
      20176.2 µs  Boundary  vk 20 up   ∅
      20243.9 µs  Ours      vk 08 down ∅
      20438.4 µs  Ours      vk 08 up   ∅
      21027.9 µs  Ours      vk 08 down ∅
      21614.9 µs  Ours      vk 08 up   ∅
      22045.7 µs  Ours      vk 08 down ∅
      22442.8 µs  Ours      vk 08 up   ∅
      22852.7 µs  Ours      vk E7 down ∅
      23070.9 µs  Ours      vk E7 up   ∅
      23641.6 µs  Ours      vk E7 down ∅
      24482.4 µs  Ours      vk E7 up   ∅
      25179.4 µs  Ours      vk E7 down ∅
      25406.1 µs  Ours      vk E7 up   ∅
      25794.1 µs  Ours      vk E7 down ∅
      25836.2 µs  Real      vk 43 down c
      26140.7 µs  Real      vk 43 up   ∅
      26243.9 µs  Ours      vk E7 up   ∅
      32493.6 µs  Real      vk 41 down a
      32896.4 µs  Real      vk 41 up   ∅
      39279.4 µs  Real      vk 54 down t
      39867.1 µs  Real      vk 54 up   ∅
      45751.9 µs  Real      vk 20 down ␠
      46258.4 µs  Real      vk 20 up   ∅
FAIL trial 129 (gaps 5–5 ms): app text "thec␠at␠", decoded "the␠cat␠", corrections 1, aborts 0
        281.6 µs  Real      vk 54 down t
       2076.5 µs  Real      vk 54 up   ∅
       8450.0 µs  Real      vk 45 down e
       8630.8 µs  Real      vk 45 up   ∅
      14453.5 µs  Real      vk 48 down h
      14660.9 µs  Real      vk 48 up   ∅
      20449.8 µs  Boundary  vk 20 down correct␠teh→the
      20481.9 µs  Boundary  vk 20 up   ∅
      20541.0 µs  Ours      vk 08 down ∅
      20714.4 µs  Ours      vk 08 up   ∅
      21047.4 µs  Ours      vk 08 down ∅
      21389.9 µs  Ours      vk 08 up   ∅
      21714.4 µs  Ours      vk 08 down ∅
      22120.1 µs  Ours      vk 08 up   ∅
      22500.3 µs  Ours      vk E7 down ∅
      23195.2 µs  Ours      vk E7 up   ∅
      24160.9 µs  Ours      vk E7 down ∅
      24852.8 µs  Ours      vk E7 up   ∅
      25391.4 µs  Ours      vk E7 down ∅
      25620.9 µs  Ours      vk E7 up   ∅
      25879.7 µs  Ours      vk E7 down ∅
      26114.9 µs  Real      vk 43 down c
      26579.4 µs  Real      vk 43 up   ∅
      26629.2 µs  Ours      vk E7 up   ∅
      32908.5 µs  Real      vk 41 down a
      33870.7 µs  Real      vk 41 up   ∅
      40346.3 µs  Real      vk 54 down t
      40746.7 µs  Real      vk 54 up   ∅
      46863.1 µs  Real      vk 20 down ␠
      47590.6 µs  Real      vk 20 up   ∅
Pass: 125/132 (94.7%) — 132 of 200 trials done so far
  gaps 8–20 ms: 106/106
  gaps 5 ms burst: 19/26
Hold duration (boundary seen by hook → hold released): p50 93 µs, p90 189 µs, p99 268 µs, max 309 µs
Engine wake-up (hook → engine thread): p50 8 µs, p99 22 µs, max 55 µs
The correction's SendInput call (14 events: 3× Backspace down/up + "the " as Unicode): p50 6083 µs, p99 8216 µs, max 10978 µs
Keys held during the correction: 0 ×132
Late held keys this run (replayed after the hold ended): 0. Early releases by the hook this run: 132.

**RUN STOPPED: foreground window is not ours (hwnd 0x37ff0c60, class "waApplication Window", thread 9084, process Wow.exe (pid 31496)): run stopped** — rerun the same command to continue; finished parts are kept.

## Hook callback timing (QueryPerformanceCounter, this run)

- all callbacks: n=3960 p50=1.9µs p90=21.0µs p99=111.8µs p99.9=154.5µs max=695.1µs mean=9.1µs
- callbacks that decoded (ToUnicodeEx inside): n=924 p50=11.3µs p90=93.7µs p99=130.1µs p99.9=696.0µs max=695.1µs mean=35.1µs
- the ToUnicodeEx call alone, flag 0x4: n=924 p50=5.5µs p90=89.3µs p99=125.8µs p99.9=691.0µs max=690.5µs mean=31.4µs
- the ToUnicodeEx call alone, flag 0: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- counters: callbacks 3960, swallowed 264, held 0, ours seen 1848; foreground-settle waits before SendInput: 1

## Layout check

Installed layouts after: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009 (unchanged). Foreground layout after: 0xf0010409 (unchanged).
