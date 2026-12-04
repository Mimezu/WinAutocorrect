# keys spike run `matrix` (target window in this process), 2026-12-03 23:03:48

Installed layouts: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009. Foreground before: hwnd 0x37ff0c60, class "waApplication Window", thread 9084, process Wow.exe (pid 31496) with layout 0xf0010409. Test window thread layout: 0xf0010409.

## Dead-key matrix: US-International (HKL 0xf0010409)

Layout learned in 6.5 ms: 5 dead keys, 56 compositions, 150 typeable chars
Dead keys: `^`=Shift+6 ```=` `~`=Shift+` `'`=' `"`=Shift+'
Dead key followed by dead key (flag 0, kernel): `"`+`"`→ret 2 """", `"`+`'`→ret 2 ""'", `"`+`^`→ret 2 ""^", `"`+```→ret 2 ""`", `"`+`~`→ret 2 ""~", `'`+`"`→ret 2 "'"", `'`+`'`→ret 2 "''", `'`+`^`→ret 2 "'^", `'`+```→ret 2 "'`", `'`+`~`→ret 2 "'~", `^`+`"`→ret 2 "^"", `^`+`'`→ret 2 "^'", `^`+`^`→ret 2 "^^", `^`+```→ret 2 "^`", `^`+`~`→ret 2 "^~", ```+`"`→ret 2 "`"", ```+`'`→ret 2 "`'", ```+`^`→ret 2 "`^", ```+```→ret 2 "``", ```+`~`→ret 2 "`~", `~`+`"`→ret 2 "~"", `~`+`'`→ret 2 "~'", `~`+`^`→ret 2 "~^", `~`+```→ret 2 "~`", `~`+`~`→ret 2 "~~"
Layout table vs the note's NFC rule: 17 differences: `"`+Y: layout emits both chars, NFC would give Ÿ; `'`+C: layout Ç vs NFC Ć; `'`+N: layout emits both chars, NFC would give Ń; `'`+c: layout ç vs NFC ć; `'`+n: layout emits both chars, NFC would give ń; `^`+C: layout emits both chars, NFC would give Ĉ; `^`+Y: layout emits both chars, NFC would give Ŷ; `^`+c: layout emits both chars, NFC would give ĉ; `^`+y: layout emits both chars, NFC would give ŷ; `~`+E: layout emits both chars, NFC would give Ẽ; `~`+I: layout emits both chars, NFC would give Ĩ; `~`+U: layout emits both chars, NFC would give Ũ; `~`+Y: layout emits both chars, NFC would give Ỹ; `~`+e: layout emits both chars, NFC would give ẽ; `~`+i: layout emits both chars, NFC would give ĩ; `~`+u: layout emits both chars, NFC would give ũ; `~`+y: layout emits both chars, NFC would give ỹ
127 cases × 3 hook modes

mode 0 (hook off): 127 cases loaded from an earlier run
mode 1 (hook on, ToUnicodeEx 0x4): 127 cases loaded from an earlier run
mode 2 (hook on, ToUnicodeEx 0): 127 cases loaded from an earlier run
| case | keys | Windows (hook off) | 0x4: app text | 0x4: decoded | flag 0: app text | flag 0: decoded | 0x4 | flag 0 |
|---|---|---|---|---|---|---|---|---|
| ^ a | Shift+6 a | â | â | â | ^^a | â | pass | FAIL |
| ^ e | Shift+6 e | ê | ê | ê | ^^e | ê | pass | FAIL |
| ^ i | Shift+6 i | î | î | î | ^^i | î | pass | FAIL |
| ^ o | Shift+6 o | ô | ô | ô | ^^o | ô | pass | FAIL |
| ^ u | Shift+6 u | û | û | û | ^^u | û | pass | FAIL |
| ^ y | Shift+6 y | ^y | ^y | ^y | ^^y | ^y | pass | FAIL |
| ^ c | Shift+6 c | ^c | ^c | ^c | ^^c | ^c | pass | FAIL |
| ^ n | Shift+6 n | ^n | ^n | ^n | ^^n | ^n | pass | FAIL |
| ^ A | Shift+6 Shift+a | Â | Â | Â | ^^A | Â | pass | FAIL |
| ^ E | Shift+6 Shift+e | Ê | Ê | Ê | ^^E | Ê | pass | FAIL |
| ^ I | Shift+6 Shift+i | Î | Î | Î | ^^I | Î | pass | FAIL |
| ^ O | Shift+6 Shift+o | Ô | Ô | Ô | ^^O | Ô | pass | FAIL |
| ^ U | Shift+6 Shift+u | Û | Û | Û | ^^U | Û | pass | FAIL |
| ^ Y | Shift+6 Shift+y | ^Y | ^Y | ^Y | ^^Y | ^Y | pass | FAIL |
| ^ C | Shift+6 Shift+c | ^C | ^C | ^C | ^^C | ^C | pass | FAIL |
| ^ N | Shift+6 Shift+n | ^N | ^N | ^N | ^^N | ^N | pass | FAIL |
| ^ Space | Shift+6 Space | ^ | ^ | ^ | ^^␠ | ^ | pass | FAIL |
| ^ t | Shift+6 t | ^t | ^t | ^t | ^^t | ^t | pass | FAIL |
| ^ s | Shift+6 s | ^s | ^s | ^s | ^^s | ^s | pass | FAIL |
| ^ ^ | Shift+6 Shift+6 | ^^ | ^^ | ^^ | ^^^^ | ^^ | pass | FAIL |
| ^ ` | Shift+6 ` | ^` | ^` | ^` | ^^`` | ^` | pass | FAIL |
| ` a | ` a | à | à | à | ``a | à | pass | FAIL |
| ` e | ` e | è | è | è | ``e | è | pass | FAIL |
| ` i | ` i | ì | ì | ì | ``i | ì | pass | FAIL |
| ` o | ` o | ò | ò | ò | ``o | ò | pass | FAIL |
| ` u | ` u | ù | ù | ù | ``u | ù | pass | FAIL |
| ` y | ` y | `y | `y | `y | ``y | `y | pass | FAIL |
| ` c | ` c | `c | `c | `c | ``c | `c | pass | FAIL |
| ` n | ` n | `n | `n | `n | ``n | `n | pass | FAIL |
| ` A | ` Shift+a | À | À | À | ``A | À | pass | FAIL |
| ` E | ` Shift+e | È | È | È | ``E | È | pass | FAIL |
| ` I | ` Shift+i | Ì | Ì | Ì | ``I | Ì | pass | FAIL |
| ` O | ` Shift+o | Ò | Ò | Ò | ``O | Ò | pass | FAIL |
| ` U | ` Shift+u | Ù | Ù | Ù | ``U | Ù | pass | FAIL |
| ` Y | ` Shift+y | `Y | `Y | `Y | ``Y | `Y | pass | FAIL |
| ` C | ` Shift+c | `C | `C | `C | ``C | `C | pass | FAIL |
| ` N | ` Shift+n | `N | `N | `N | ``N | `N | pass | FAIL |
| ` Space | ` Space | ` | ` | ` | ``␠ | ` | pass | FAIL |
| ` t | ` t | `t | `t | `t | ``t | `t | pass | FAIL |
| ` s | ` s | `s | `s | `s | ``s | `s | pass | FAIL |
| ` ` | ` ` | `` | `` | `` | ```` | `` | pass | FAIL |
| ` ^ | ` Shift+6 | `^ | `^ | `^ | ``^^ | `^ | pass | FAIL |
| ~ a | Shift+` a | ã | ã | ã | ~~a | ã | pass | FAIL |
| ~ e | Shift+` e | ~e | ~e | ~e | ~~e | ~e | pass | FAIL |
| ~ i | Shift+` i | ~i | ~i | ~i | ~~i | ~i | pass | FAIL |
| ~ o | Shift+` o | õ | õ | õ | ~~o | õ | pass | FAIL |
| ~ u | Shift+` u | ~u | ~u | ~u | ~~u | ~u | pass | FAIL |
| ~ y | Shift+` y | ~y | ~y | ~y | ~~y | ~y | pass | FAIL |
| ~ c | Shift+` c | ~c | ~c | ~c | ~~c | ~c | pass | FAIL |
| ~ n | Shift+` n | ñ | ñ | ñ | ~~n | ñ | pass | FAIL |
| ~ A | Shift+` Shift+a | Ã | Ã | Ã | ~~A | Ã | pass | FAIL |
| ~ E | Shift+` Shift+e | ~E | ~E | ~E | ~~E | ~E | pass | FAIL |
| ~ I | Shift+` Shift+i | ~I | ~I | ~I | ~~I | ~I | pass | FAIL |
| ~ O | Shift+` Shift+o | Õ | Õ | Õ | ~~O | Õ | pass | FAIL |
| ~ U | Shift+` Shift+u | ~U | ~U | ~U | ~~U | ~U | pass | FAIL |
| ~ Y | Shift+` Shift+y | ~Y | ~Y | ~Y | ~~Y | ~Y | pass | FAIL |
| ~ C | Shift+` Shift+c | ~C | ~C | ~C | ~~C | ~C | pass | FAIL |
| ~ N | Shift+` Shift+n | Ñ | Ñ | Ñ | ~~N | Ñ | pass | FAIL |
| ~ Space | Shift+` Space | ~ | ~ | ~ | ~~␠ | ~ | pass | FAIL |
| ~ t | Shift+` t | ~t | ~t | ~t | ~~t | ~t | pass | FAIL |
| ~ s | Shift+` s | ~s | ~s | ~s | ~~s | ~s | pass | FAIL |
| ~ ~ | Shift+` Shift+` | ~~ | ~~ | ~~ | ~~~~ | ~~ | pass | FAIL |
| ~ ^ | Shift+` Shift+6 | ~^ | ~^ | ~^ | ~~^^ | ~^ | pass | FAIL |
| ' a | ' a | á | á | á | ''a | á | pass | FAIL |
| ' e | ' e | é | é | é | ''e | é | pass | FAIL |
| ' i | ' i | í | í | í | ''i | í | pass | FAIL |
| ' o | ' o | ó | ó | ó | ''o | ó | pass | FAIL |
| ' u | ' u | ú | ú | ú | ''u | ú | pass | FAIL |
| ' y | ' y | ý | ý | ý | ''y | ý | pass | FAIL |
| ' c | ' c | ç | ç | ç | ''c | ç | pass | FAIL |
| ' n | ' n | 'n | 'n | 'n | ''n | 'n | pass | FAIL |
| ' A | ' Shift+a | Á | Á | Á | ''A | Á | pass | FAIL |
| ' E | ' Shift+e | É | É | É | ''E | É | pass | FAIL |
| ' I | ' Shift+i | Í | Í | Í | ''I | Í | pass | FAIL |
| ' O | ' Shift+o | Ó | Ó | Ó | ''O | Ó | pass | FAIL |
| ' U | ' Shift+u | Ú | Ú | Ú | ''U | Ú | pass | FAIL |
| ' Y | ' Shift+y | Ý | Ý | Ý | ''Y | Ý | pass | FAIL |
| ' C | ' Shift+c | Ç | Ç | Ç | ''C | Ç | pass | FAIL |
| ' N | ' Shift+n | 'N | 'N | 'N | ''N | 'N | pass | FAIL |
| ' Space | ' Space | ' | ' | ' | ''␠ | ' | pass | FAIL |
| ' t | ' t | 't | 't | 't | ''t | 't | pass | FAIL |
| ' s | ' s | 's | 's | 's | ''s | 's | pass | FAIL |
| ' ' | ' ' | '' | '' | '' | '''' | '' | pass | FAIL |
| ' ^ | ' Shift+6 | '^ | '^ | '^ | ''^^ | '^ | pass | FAIL |
| " a | Shift+' a | ä | ä | ä | ""a | ä | pass | FAIL |
| " e | Shift+' e | ë | ë | ë | ""e | ë | pass | FAIL |
| " i | Shift+' i | ï | ï | ï | ""i | ï | pass | FAIL |
| " o | Shift+' o | ö | ö | ö | ""o | ö | pass | FAIL |
| " u | Shift+' u | ü | ü | ü | ""u | ü | pass | FAIL |
| " y | Shift+' y | ÿ | ÿ | ÿ | ""y | ÿ | pass | FAIL |
| " c | Shift+' c | "c | "c | "c | ""c | "c | pass | FAIL |
| " n | Shift+' n | "n | "n | "n | ""n | "n | pass | FAIL |
| " A | Shift+' Shift+a | Ä | Ä | Ä | ""A | Ä | pass | FAIL |
| " E | Shift+' Shift+e | Ë | Ë | Ë | ""E | Ë | pass | FAIL |
| " I | Shift+' Shift+i | Ï | Ï | Ï | ""I | Ï | pass | FAIL |
| " O | Shift+' Shift+o | Ö | Ö | Ö | ""O | Ö | pass | FAIL |
| " U | Shift+' Shift+u | Ü | Ü | Ü | ""U | Ü | pass | FAIL |
| " Y | Shift+' Shift+y | "Y | "Y | "Y | ""Y | "Y | pass | FAIL |
| " C | Shift+' Shift+c | "C | "C | "C | ""C | "C | pass | FAIL |
| " N | Shift+' Shift+n | "N | "N | "N | ""N | "N | pass | FAIL |
| " Space | Shift+' Space | " | " | " | ""␠ | " | pass | FAIL |
| " t | Shift+' t | "t | "t | "t | ""t | "t | pass | FAIL |
| " s | Shift+' s | "s | "s | "s | ""s | "s | pass | FAIL |
| " " | Shift+' Shift+' | "" | "" | "" | """" | "" | pass | FAIL |
| " ^ | Shift+' Shift+6 | "^ | "^ | "^ | ""^^ | "^ | pass | FAIL |
| AltGr e (é) | AltGr+e | é | é | é | é | é | pass | pass |
| AltGr a (á) | AltGr+a | á | á | á | á | á | pass | pass |
| AltGr i (í) | AltGr+i | í | í | í | í | í | pass | pass |
| AltGr o (ó) | AltGr+o | ó | ó | ó | ó | ó | pass | pass |
| AltGr u (ú) | AltGr+u | ú | ú | ú | ú | ú | pass | pass |
| AltGr , (ç) | AltGr+, | ç | ç | ç | ç | ç | pass | pass |
| AltGr n (ñ) | AltGr+n | ñ | ñ | ñ | ñ | ñ | pass | pass |
| AltGr y (ü) | AltGr+y | ü | ü | ü | ü | ü | pass | pass |
| AltGr p (ö) | AltGr+p | ö | ö | ö | ö | ö | pass | pass |
| AltGr q (ä) | AltGr+q | ä | ä | ä | ä | ä | pass | pass |
| AltGr s (ß) | AltGr+s | ß | ß | ß | ß | ß | pass | pass |
| AltGr 5 (€) | AltGr+5 | € | € | € | € | € | pass | pass |
| AltGr [ («) | AltGr+[ | « | « | « | « | « | pass | pass |
| AltGr ] (») | AltGr+] | » | » | » | » | » | pass | pass |
| AltGr vkBF (¿) | AltGr+vkBF | ¿ | ¿ | ¿ | ¿ | ¿ | pass | pass |
| AltGr 1 (¡) | AltGr+1 | ¡ | ¡ | ¡ | ¡ | ¡ | pass | pass |
| word don't | d o n ' Space t | don't | don't | don't | don''␠t | don't | pass | FAIL |
| word l'été | l ' Space AltGr+e t AltGr+e | l'été | l'été | l'été | l''␠été | l'été | pass | FAIL |
| word ça | AltGr+, a | ça | ça | ça | ça | ça | pass | pass |
| word naïve | n a Shift+' i v e | naïve | naïve | naïve | na""ive | naïve | pass | FAIL |
| word où | o ` u | où | où | où | o``u | où | pass | FAIL |
| word Ê | Shift+6 Shift+e | Ê | Ê | Ê | ^^E | Ê | pass | FAIL |

**US-International**: flag 0x4: 127/127 pass (app text intact in 127, decoded matches in 127); flag 0: 17/127 pass (app text intact in 17).

## Dead-key matrix: US (1009:00000409) (HKL 0x4091009)

Layout learned in 9.5 ms: 0 dead keys, 0 compositions, 95 typeable chars
Dead keys:
Dead key followed by dead key (flag 0, kernel): 
Layout table vs the note's NFC rule: 0 differences
  (word l'été not typeable on this layout, skipped)
  (word ça not typeable on this layout, skipped)
  (word naïve not typeable on this layout, skipped)
  (word où not typeable on this layout, skipped)
  (word Ê not typeable on this layout, skipped)
1 cases × 3 hook modes

mode 0 (hook off): 1 cases in 0.1 s
mode 1 (hook on, ToUnicodeEx 0x4): 1 cases in 0.1 s

**Stopped during the matrix: foreground window is not ours (hwnd 0x37ff0c60, class "waApplication Window", thread 9084, process Wow.exe (pid 31496)): run stopped** (cases done per mode: off 1, 0x4 1, flag 0 0). Finished modes are saved; rerun to continue.


**RUN STOPPED: foreground window is not ours (hwnd 0x37ff0c60, class "waApplication Window", thread 9084, process Wow.exe (pid 31496)): run stopped** — rerun the same command to continue; finished parts are kept.

## Hook callback timing (QueryPerformanceCounter, this run)

- all callbacks: n=11 p50=6.5µs p90=158.0µs p99=206.0µs p99.9=206.0µs max=205.0µs mean=44.5µs
- callbacks that decoded (ToUnicodeEx inside): n=5 p50=91.6µs p90=206.0µs p99=206.0µs p99.9=206.0µs max=205.0µs mean=93.5µs
- the ToUnicodeEx call alone, flag 0x4: n=5 p50=88.3µs p90=201.0µs p99=201.0µs p99.9=201.0µs max=200.1µs mean=90.0µs
- the ToUnicodeEx call alone, flag 0: n=0 p50=0.0µs p90=0.0µs p99=0.0µs p99.9=0.0µs max=0.0µs mean=0.0µs
- counters: callbacks 11, swallowed 0, held 0, ours seen 0; foreground-settle waits before SendInput: 2

## Layout check

Installed layouts after: 0x04090409, 0xf0010409, 0x04091009, 0x040c040c, 0xf0201009, 0x10091009 (unchanged). Foreground layout after: 0x04091009 (different window in front now).
