# 04 - Product and UX research

Research note for WinAutocorrect. Written 2026-12-03. Web research plus reasoning; sources are linked inline and listed at the end. Where a claim is my own inference or is uncertain, the text says so.

Scope of this note: competitors and prior art, failure modes, interaction design (corrections, undo, learning, ghost text, translate hotkey, on/off), the full settings list, privacy and trust, and the ten signature features. The engine (how to hook keys, how to find the caret, dictionaries, language models) and the settings window style are covered by other notes. I mention engine facts only where they drive a UX decision.

---

## 0. The short version

- Every system-wide autocorrect on the market is hated for the same five reasons: it changes a word the user meant ("ducking"), it mangles names, it picks the wrong language, it adds lag or breaks shortcuts, and its UI gets in the way. Each one is avoidable by policy, not by a smarter model.
- The two best-liked designs are Gboard/SwiftKey on phones (backspace undoes a correction) and iOS 17 (one revert teaches it). Copy both. iOS 17's weakness is that the underline is too subtle and there is no learned-words list. Fix both.
- Ghost text works when it is short, appears after a pause, and is accepted with a key that would otherwise do nothing. Tab is the industry convention but it is the wrong key for a system-wide tool. Recommend Right arrow (whole suggestion), Ctrl+Right (one word), and double-tap Space (whole suggestion), all three only while a suggestion is visible and the caret is at the end of the text.
- Only touch the word that was just finished. Never rewrite anything earlier in the sentence. This one rule removes most of the iOS 17 anger.
- Store no keystroke log. Store learned words, counters and settings, encrypted with DPAPI (user scope). Only the translate hotkey sends text to BridgeControl, and only the text it is about to replace. Show a "what left this machine" counter.

---

## 1. Competitors and prior art

### 1.1 Windows built-in: "Show text suggestions when typing on the physical keyboard" and "Autocorrect misspelled words"

What it is. Windows 10 and 11 have optional hardware-keyboard text suggestions and an autocorrect toggle under Settings > Time & language > Typing (Windows 11) or Settings > Devices > Typing > Hardware keyboard (Windows 10). Both are off by default. Suggestions appear in a small bar above the caret; you pick one with Up arrow, then Left/Right, then Enter, or you click it; Esc dismisses. There is a "Multilingual text suggestions" option that needs the main toggle on ([Microsoft support](https://support.microsoft.com/en-US/accessibility/windows/enable-text-suggestions-in-windows), [Windows Club](https://www.thewindowsclub.com/enable-text-prediction-for-hardware-keyboard-windows-10), [ElevenForum](https://elevenforum.com/t/turn-on-or-off-autocorrect-misspelled-words-in-windows-11.9982/post-213351)).

What it does well. Nothing to install. Multilingual option exists. It is conservative: a Microsoft Q&A answer frames it as optional because automatic replacement can change meaning in professional writing ([Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/5651982/autocorrect)).

What it does badly, from complaints.
- Limited reach. It works in Windows apps (Edge, Notepad, Teams, Word) but community guides report it does not work in Chrome; one writer found it working in Firefox, so coverage is inconsistent and undocumented ([Windows Club](https://www.thewindowsclub.com/enable-text-prediction-for-hardware-keyboard-windows-10), [WindowsDigitals](https://windowsdigitals.com/?p=813)).
- Users report it silently not working at all, or the toggles missing from Settings ([Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/3997472/problem-with-text-suggestions-from-windows), [Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/5651982/autocorrect)).
- Right-click suggestions "WAY off base" after an update ([Tech Community](https://techcommunity.microsoft.com/t5/windows-11/something-changed-with-spelling-and-grammar-checking/m-p/3965109)).
- The suggestion bar needs three keystrokes (Up, arrow, Enter) to accept. Nobody uses it at speed.
- No learning UI, no per-app control, no undo gesture.

Lesson. Coverage must be universal (that is the whole point of a hook-based tool), the accept gesture must be one action, and the user must be told when the tool is active.

Important for this project: if the user has Windows autocorrect on at the same time, the two will fight. Lightkey reviewers hit exactly this ([G2](https://www.g2.com/products/lightkey/reviews)). The first-run flow should detect the Windows setting and offer to turn it off.

### 1.2 Microsoft Editor / Word / Outlook text predictions

What it is. Word and Outlook (Windows) show grey inline text predictions; Tab or Right arrow accepts; English only ([Microsoft support](https://support.microsoft.com/en-US/Outlook/use-text-predictions-in-outlook-for-windows)). Word's autocorrect is undone with Ctrl+Z right after the change, or with the "AutoCorrect Options" lightning-bolt button which offers "Change back to ..." and "Stop automatically correcting ..." ([Microsoft support](https://support.microsoft.com/en-us/Word/autocorrect-options)).

Good. The lightning-bolt menu is the best desktop undo UI so far: it offers revert and "stop correcting this" in one place, right at the word. Right arrow as a second accept key is smart because it is a no-op at the end of the text.

Bad.
- A large "TAB" badge flashes next to each prediction. A fast typist calls it "very distracting" and there is no setting to hide only the badge ([Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/5855470/love-auto-suggestion-do-not-like-the-tab-flashing)). Ghost text must not carry a hint label by default.
- Custom AutoCorrect entries get lost after Office or Windows updates: "hours of autocorrect inputting" gone ([Tech Community](https://techcommunity.microsoft.com/t5/word/fixing-word-autocorrect/m-p/670868/highlight/true)). Learned data must be in a plain, exportable file the user owns.
- Proofing languages change unexpectedly in new Outlook, a known issue ([Microsoft support](https://support.microsoft.com/en-us/support/known-issues/microsoft-editor-proofing-or-spellcheck-languages-change-unexpectedly-in-new-outlook-for-windows)). Language must never be a mode the user has to manage.
- Users ask for per-rule control: capitalise "i" but do not touch "don't" ([Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/5651982/autocorrect)). Each correction family needs its own toggle.

### 1.3 Grammarly for Windows

What it is. A desktop app that overlays a floating widget (now a tab on the right screen edge) over text fields in any app and underlines issues.

Good. Universal coverage. A "Turn off Grammarly for 1 hour" menu item and a per-app block list ("Blocked by you") ([Grammarly support](https://support.grammarly.com/hc/en-us/articles/4406998780813)). Clear "not a keylogger" page that explains when text is read ([Grammarly support](https://support.grammarly.com/hc/en-us/articles/360003816032-Is-Grammarly-a-keylogger)).

Bad, from forums.
- Conflicts with other apps: PreForm, Zotero, Obsidian (widget appears inconsistently or never on Windows) ([Formlabs forum](https://forum.formlabs.com/t/strange-conflict-between-preform-and-grammarly/34966), [Zotero forums](https://forums.zotero.org/discussion/124426/grammarly-desktop-application-not-working-with-zotero), [Obsidian forum](https://forum.obsidian.md/t/inconsistent-popup-from-grammarly-desktop-app-on-windows/72797)).
- Performance: Shotcut "running very slowly" with Grammarly; on macOS "all the lag immediately disappeared" when it was quit; Word freezes when both Grammarly and Word's checker are on ([Shotcut forum](https://forum.shotcut.org/t/shotcut-is-running-very-slowly-with-grammarly/32087), [r/Grammarly](https://redlib.hbubli.cc/r/Grammarly/comments/1j73dch/macos_horrible_performance_issues/mj1kyxa), [WPS guide](https://www.wps.com/office-quick-solution/office-app-problems/fix-microsoft-office-freezing-caused-by-grammarly-on-windows-11/)).
- The floating widget blocks buttons and text boxes; Grammarly has a support page titled "Grammarly overlaps my text or text area" ([Grammarly support](https://support.grammarly.com/hc/en-us/articles/4410364740877-Grammarly-overlaps-my-text-or-text-area), [G2](https://www.g2.com/products/grammarly)).
- It activates inside password managers (Enpass users ask how to block it) ([Enpass forum](https://discussion.enpass.io/topic/28120-block-grammarly-for-windows-from-being-triggered-in-enpass/)).
- Cloud processing. Text goes to Grammarly servers whenever a feature is active ([Grammarly privacy](https://www.grammarly.com/privacy)).

Lesson. No persistent on-screen widget. Password managers are in the default off list. Everything local except the translate hotkey.

### 1.4 LanguageTool for Windows

A grammar checker with a Windows desktop app that underlines inside Outlook, Notepad and others. A G2 reviewer praises it for multilingual writing ([G2](https://www.g2.com/products/languagetool)). Forum threads in 2025 report "Desktop causes stuttering", "Severe lag in new Outlook" and memory growing through the day ([LanguageTool forum](https://forum.languagetool.org/t/languagetool-for-desktop-major-bug/8704)). Install failures via .appinstaller are common ([LanguageTool help](https://help.languagetool.org/en/articles/311198-languagetool-for-windows-cannot-be-installed-using-the-provided-appinstaller-file)). Lesson: a background text tool is judged on lag and memory first. Budget them and show them in the UI (an "engine health" line in Advanced).

### 1.5 Lightkey (Windows)

What it is. Predictive typing for Windows. Claims up to 18 words ahead including punctuation, one prediction per keystroke, Tab to accept, 80+ languages for spelling ([lightkey.io](https://lightkey.io/)). Native in Word, Outlook, PowerPoint and a Chrome extension; elsewhere "Lightkey Anywhere": hold Alt and click into a text box to attach it ([Lightkey](https://www.lightkey.io/predictive-text-in-microsoft-office)).

Good. Local, no cloud. Learns the user's style. One suggestion at a time, not a list.

Bad. Conflicts with Windows' own text prediction ([G2](https://www.g2.com/products/lightkey/reviews)). Chrome extension "REALLY lacking" ([Product Hunt](https://www.producthunt.com/products/lightkey-predictive-typing-for-windows/reviews)). Spacing before punctuation needs manual fixes. Broken by new Outlook because VSTO add-ins are not supported ([Lightkey](https://www.lightkey.io/post/how-to-reactivate-lightkey-in-outlook)). Pop-up suggestions "at times annoying" ([Findstack](https://findstack.com/products/lightkey/reviews)). Single-machine licence.

Lesson. Per-app integrations rot. A hook-plus-overlay design is more robust than add-ins. The Alt+click "attach here" idea is a good manual fallback for fields we cannot read.

### 1.6 Typing Assistant (Sumit Software)

Old Windows word-prediction tool: prediction, autocompletion, expansion, autocorrection, learns new words as you type. Praised by a translator for its dictionaries and by an AlternativeTo user as "the best" of the expanders; recommended by The Guardian in 2018 ([AlternativeTo](https://alternativeto.net/software/typing-assistant-by-sumit-software-/about), [ProZ](https://www.proz.com/translation-articles/articles/4195/1/edit), [Guardian via PressReader](https://www.pressreader.com/usa/the-guardian-usa/20181207/282252371606648)). Little recent activity. Lesson: a learning dictionary is valued by multilingual users; the market has left this niche open on Windows.

### 1.7 PhraseExpress

Text expander with an autocorrect feature, works in any text field. G2 and Capterra reviews: time saved offset by "crashes or hangs"; autocorrect "underperforms"; Word-specific autocorrect problems documented in its help ([G2](https://g2.com/products/phrase-express/reviews), [Softpedia](https://www.softpedia.com/reviews/windows/PhraseExpress-57658.shtml)). Lesson: stability beats features.

### 1.8 Espanso

Open-source Rust text expander. Relevant options: `undo_backspace` (default true: Backspace right after an expansion reverts it), `toggle_key` (double-press a key to disable, off by default since 2.1.2), `backend: auto|inject|clipboard`, `preserve_clipboard: true`, `show_notifications`, `word_separators` ([Espanso options](https://espanso.org/docs/configuration/options/)). Per-app config: `filter_exec` (executable path, full support on Windows), `filter_title` (regex, less stable), `enable: false` to switch off in an app; `#detect#` typed into any app shows the values to use ([Espanso app-specific](https://espanso.org/docs/configuration/app-specific-configurations/)). Community notes that expanders "function like keyloggers" and that is a trust problem ([ItsFOSS](https://itsfoss.com/espanso)).

Lesson. Espanso's option set is a good minimum for ours: backspace-undo, clipboard preservation, per-exe rules, a "detect this app" helper. It is also written in Rust, so its Windows injection code is worth reading.

### 1.9 AutoHotkey AutoCorrect scripts (AutoCorrect.ahk, AutoCorrect2)

The 2007 AutoCorrect.ahk and kunkel321's AutoCorrect2 (AHK v2) are hotstring lists: a typo trigger and its replacement, fired on a word separator. AutoCorrect2 adds a HotstringHelper that shows which words a trigger would fix and which real words it would wrongly change ("Misspells box"), with web frequencies, and an AutoCorrect Log with analysis tools ([AutoHotkey forum](https://www.autohotkey.com/boards/viewtopic.php?p=569195), [AutoCorrect2 README](https://github.com/kunkel321/AutoCorrect2)).

Good. The "would this rule break a real word?" check is exactly the right safety analysis. Logging corrections and manual fixes to improve the list is the manual version of our revert-learning.

Bad. Static lists, English only, no language detection, no context, every rule is global. AHK itself is sometimes blocked by multiplayer games because "it's impossible to know what the script is doing" ([Steam discussion](https://steamcommunity.com/app/2073850/discussions/0/7119694909421560880), anecdotal).

### 1.10 Cotypist (macOS, 2025-2026) and its open-source cousins

Cotypist is the current reference for system-wide ghost text. Local model (Gemma 4 E2B by default), Apple Silicon only, inline grey text in the host app's font via the accessibility APIs. Tab accepts the next word; repeated Tab takes one word at a time; number keys 1-3 pick between word options; keep typing to dismiss. Typo fixes are offered inline and applied with Tab; nothing is corrected silently on the free tier. Personalisation levels Gentle/Balanced/Strong; completion length setting; per-app custom instructions; code editors off by default; battery modes; password fields hidden by macOS and password managers ignored; detected passwords and API keys stripped before storage ([cotypist.app](https://cotypist.app/), [HyperWrite review](https://www.hyperwriteai.com/blog/cotypist-review), [MacStories](https://macstories.net/sponsored/cotypist-smart-autocomplete-for-your-whole-mac-sponsor/)).

Reception. Gruber: suggestions "eerily good", and that is why he personally does not want them; they pull him out of his own writing ([Daring Fireball](https://daringfireball.net/linked/2026/06/18/cotypist)). MacSparky: "spooky-good" but some writers find mid-sentence completions distracting ([MacSparky](https://www.macsparky.com/blog/2026/05/cotypist-brings-smart-autocomplete-to-every-mac-app/)). Complaints: fast typists finish the word before reading the suggestion; sometimes fails to complete after Tab or leaves a stray space; subscription for local software; 1-2.5 GB RAM ([HyperWrite](https://www.hyperwriteai.com/blog/cotypist-review)).

Open-source equivalents: Cotabby (Tab = next word, backtick = whole suggestion, Esc or typing dismisses, all rebindable; blocked in secure fields; optional screen-recording permission to match the host font) ([GitHub](https://github.com/FuJacob/cotabby)); KeyType; GhostType (click-through overlay window at the caret, Tab accept, Esc dismiss, local OpenAI-compatible server, keystroke-buffer fallback for Electron apps that expose no text) ([dev.to](https://dev.to/mk668a/i-built-ghosttype-copilot-style-ghost-text-completion-for-every-app-on-macos-1o16)).

Windows side, 2025-2026. Thin. Plume (MIT) is a floating Windows assistant that reads the focused field through UI Automation, shows suggestions as clickable chips, not inline, and never records keystrokes ([GitHub](https://github.com/b7s/plume)). Universal Copilot is a hackathon prototype with a transparent overlay for ghost text and a hook that intercepts only Tab and Esc; its own write-up says not all apps expose caret or text information consistently ([Devpost](https://devpost.com/software/universal-copilot)). TextRecast rewrites selected text with a local SLM ([dev.to](https://dev.to/snss5312/i-built-textrecast-a-local-windows-writing-assistant-with-net-and-an-slm-51gi)). I found no mature Windows product that does inline ghost text system-wide. Cotypist has a Windows waitlist ([cotypist.app](https://cotypist.app/)). That is the gap this project fills.

### 1.11 Apple macOS Sonoma+ and iOS 17+ inline predictions and autocorrect

macOS: inline prediction in grey; Space accepts; keep typing to ignore; toggle "Show inline predictive text" per input source ([Apple support](https://support.apple.com/guide/mac-help/mchlp2299)). AppleInsider found accepting with Space "very quickly becomes a natural, unthinking step"; others find it "more annoying than useful" and an experienced touch typist called it simply annoying ([AppleInsider](https://appleinsider.com/inside/macos-sonoma/tips/how-to-use-or-disable-inline-predictive-text-in-macos-sonoma), [MacSales](https://eshop.macsales.com/blog/87830-how-to-use-inline-predictive-text-to-speed-up-typing-in-macos-sonoma/)).

iOS 17: autocorrected words get a light-blue underline; tap it to see what you typed, revert, or pick another suggestion. If you revert, iOS stops autocorrecting that word when typed that way again, but still underlines it red. Inline predictions in grey, accepted with Space; multi-word predictions sometimes. Transformer model covers English, Spanish and French. Predictions only appear in native text views, not web-based apps ([MacStories iOS 17 review](https://www.macstories.net/stories/ios-and-ipados-17-the-macstories-review/9), [MacRumors](https://www.macrumors.com/guide/ios-17-keyboard)).

Complaints: "the underlined word disappears so fast it's hard to tell that it just fixed it" ([MacRumors forums](https://forums.macrumors.com/threads/ios-17-whats-new-with-autocorrect-dictation-and-the-keyboard.2397090/page-4)); words changed "far back in a sentence without warning"; apostrophes added; "half or more of the messages" need fixing ([Apple Discussions](https://discussions.apple.com/thread/255409530?page=2), [MacRumors forums](https://forums.macrumors.com/threads/autocorrect-not-improved.2403043/page-2)); bilingual users: English words corrected into French even with English first, French/Italian always corrected to English, removing a language does not fix it ([MacRumors forums](https://forums.macrumors.com/threads/french-autocorrect-taking-over.2245906), [Apple Discussions](https://discussions.apple.com/thread/8257667?page=1)); "it annoys me especially since I'm bilingual" ([Apple Discussions](https://discussions.apple.com/thread/255193442)). No way to view learned words; only "Reset Keyboard Dictionary" which wipes everything ([Apple iPhone guide](https://support.apple.com/bn-in/guide/iphone/iph6d01d862/14.0), [Cult of Mac](https://www.cultofmac.com/501494/how-to-remove-embarrassing-word-suggestions-from-the-ios-keyboard/)).

Also relevant: iOS has a "." shortcut where double-tap Space inserts a period and a space ([Apple support](https://support.apple.com/104995)). That is the gesture the user proposed for accepting ghost text. On Windows there is no such shortcut, so double Space is free. See 2.3.

### 1.12 Gboard and SwiftKey (mobile)

Gboard: "Undo auto-correct on backspace" setting (2020); in 2025 a tap on a highlighted corrected word offers the original as a suggestion, which Android Authority calls better because backspace-undo "can sometimes undo valid corrections when you're just trying to fix a simple spacing issue" ([9to5Google](https://9to5google.com/2020/08/10/gboard-undo-autocorrect-smart-completion/), [Android Authority](https://www.androidauthority.com/gboard-tap-to-undo-auto-corrections-3604970)). SwiftKey has the same "Undo autocorrect on backspace" option (Android) ([Microsoft support](https://support.microsoft.com/en-us/topic/how-to-use-undo-autocorrect-on-backspace-8fe9c0f2-03f4-44fd-8b57-385bf0580593)). Both have a personal dictionary you can edit.

Bilingual: SwiftKey's multilingual predictions "as close to perfect as you can get"; a Samsung user says it handles French and English well with corrections in the language you are typing ([MacRumors forums](https://forums.macrumors.com/threads/multi-lingual-keyboard.2022871/), [Samsung community](https://r1.community.samsung.com/t5/galaxy-s/auto-correct-on-samsung-s8-plus-keyboard/td-p/530122)). Gboard's EN/FR correction is "the only thing keeping me on Gboard" for one privacy-keyboard user ([GrapheneOS forum](https://discuss.grapheneos.org/d/10592-cant-make-multilingual-typing-work-enfr)).

Lesson. Mixed-language typing without a mode switch is a solved problem on phones and the thing bilingual users value most. It is the number one way to beat the iPhone keyboard.

### 1.13 GitHub Copilot and Gmail Smart Compose (the ghost-text conventions)

Copilot: Tab accepts the whole suggestion; Ctrl+Right (Windows) accepts the next word; Ctrl+Alt+Right accepts the next line; Esc dismisses ([GitHub docs](https://docs.github.com/en/copilot/reference/keyboard-shortcuts), [VS Code docs](https://code.visualstudio.com/docs/editing/ai-powered-suggestions.md)). Partial accept was a long-requested feature ([GitHub community](https://github.com/orgs/community/discussions/12426)).

Gmail Smart Compose: faint grey text, Tab accepts the whole suggestion and moves the caret to its end; no partial accept ([Google support](https://support.google.com/mail/answer/9116836), [Neowin](https://www.neowin.net/news/google-io-2018-gmail-will-get-smart-compose-later-this-month)). The Smart Compose paper is about latency and model, not interaction, but its key constraint is worth copying: suggestions must arrive fast enough to feel instant or they are ignored ([arXiv](https://arxiv.org/abs/1906.00080)).

Why Tab works there and not for us: Raymond Chen explains that Windows dialogs do not use Tab for autocomplete because Tab "already has some other meaning" (moving between controls) and changing it breaks muscle memory and accessibility ([Old New Thing](https://devblogs.microsoft.com/oldnewthing/20061109-01/?p=29073)). Copilot and Gmail own their text box. We do not.

### 1.14 What the research literature adds

- Prediction can cost time. A crowd-sourced study found word prediction saved 3.43 characters per phrase but added about two seconds, so it slowed entry overall ([Arnold et al. 2020](https://iis.seas.harvard.edu/papers/arnold20predictive.pdf)). Accurate suggestions improved speed on phone and tablet but not on desktop; inline completions are used more than button bars on desktop ([Device vs Word Suggestions, CHI](https://hal.archives-ouvertes.fr/hal-03172202/file/Device_vs__Word_Suggestions__CHI_Version_-2.pdf)). Lesson: on a PC the value of ghost text is not speed. It is reduced effort and help with the second language. Keep suggestions short so reading cost stays low.
- Autocorrect error rate lower bound of about 8.4 % (share of corrections the user manually changed) ([Putze et al. 2020, citing Buschek](https://media.suub.uni-bremen.de/bitstream/elib/7008/1/Putze_Platform%20for%20studying%20Self-repairing%20auto-correction_2020_accepted-version_PDF-A.pdf)). Lesson: even a good engine is wrong roughly one time in twelve. Undo must be instant and cheap.
- Autocorrect failures measurably raise frustration and mental and physical demand ([Alharbi and Stuerzlinger, GI 2022, "Auto-Cucumber"](https://graphicsinterface.org/proceedings/gi2022/gi2022-16)). Autocorrections are only about 0.6 % of events in the wild, yet they dominate what people remember ([Kneifel et al. 2022](https://vvise.iat.sfu.ca/user/data/papers/autocorrectpersonality.pdf)). Lesson: one wrong correction costs more trust than ten right ones earn. Bias to "do nothing" when unsure.

### 1.15 Why people turn autocorrect off: the failure modes, and how to design against each

| # | Failure mode | Seen in | Design rule |
|---|---|---|---|
| 1 | "Ducking": a real word the user meant is replaced by another real word | iOS, Word, every phone | Never replace a word that is in any active dictionary or the personal list. Only correct non-words. Require edit distance 1 (2 for words of 8+ letters) and a clear best candidate. No profanity filter. When two candidates are close, do nothing. |
| 2 | Names, acronyms, invented words mangled | iOS, Word, AHK lists | Skip words with a capital letter not at sentence start, ALL CAPS, digits, mixed case, underscores, or inside URLs, emails, paths, @handles, #tags, code-like tokens. Skip a word the user already typed unchanged earlier in the same field. Add any unknown word typed 2-3 times to the personal list automatically. A protected-words list the user can bulk-import. |
| 3 | Wrong language | iOS (English into French and back), Outlook language drift | No language mode. Score each word against both dictionaries plus sentence context. If a word is valid in either language, leave it. Correct towards the language of the surrounding words. Never ask the user to switch language. |
| 4 | Lag | Grammarly, LanguageTool | The hook copies the key to a queue and returns in microseconds. All analysis is asynchronous and happens after the separator. Windows silently removes a low-level hook that is too slow, with a cap of 1000 ms on Windows 10 1709+ ([LowLevelKeyboardProc](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc)). Self-monitor the hook time and warn in the tray if it ever exceeds 1 ms. |
| 5 | Broken shortcuts | AHK scripts, text expanders | Any key with Ctrl, Alt or Win held clears the word buffer and is never touched. The tool intercepts only (a) its own configured hotkeys and (b) the accept keys, and (b) only while ghost text is visible and the caret is at the end of the text. Nothing else is ever swallowed. |
| 6 | Ghost text or widgets overlaying UI | Grammarly widget, Outlook TAB badge, Lightkey pop-ups | Click-through, non-activating overlay only. No badges, no hint labels, no icons near the caret. Hide when the host opens a popup (address bar dropdown, IntelliSense), when the caret cannot be located, on scroll, on focus change. Off by default in browsers' address and search bars, code editors, terminals, spreadsheets. |
| 7 | Correcting words far back in the sentence | iOS 17 | Touch only the word just finished. Never rewrite earlier words. The translate hotkey is the single exception and it is explicit. |
| 8 | Fighting the user: re-correcting a reverted word | iOS pre-17, Word | After one revert, suppress that correction for the rest of the session. After the configured count (default 2), learn it permanently and tell the user. |
| 9 | Learned data lost | Word custom lists after updates | Plain JSON files in the user profile, exportable, and a one-click backup. Never in a format only this app can read. |
| 10 | Two autocorrects fighting | Lightkey vs Windows prediction, Grammarly vs Word | First run detects Windows "Autocorrect misspelled words" and Word's "Replace text as you type" and offers to turn them off or to disable itself in Word. |
| 11 | Clipboard clobbered | Expanders using paste | Preserve and restore the clipboard around any paste-based insertion (Espanso `preserve_clipboard`). Prefer key injection for short text. |
| 12 | Password and secret fields | Grammarly in Enpass | Honour UIA IsPassword ([IUIAutomationElement](https://learn.microsoft.com/en-us/windows/desktop/api/UIAutomationClient/nf-uiautomationclient-iuiautomationelement-get_currentispassword)), the ES_PASSWORD style, and a default off list of password managers and banks. Never buffer keystrokes in those fields. |
| 13 | Games and anti-cheat | AHK blocked by multiplayer games | Off by default when the foreground window is a fullscreen D3D app or a known game; optionally unhook completely while a game runs, not just ignore. Evidence that WH_KEYBOARD_LL alone triggers bans is not established, but the risk is real enough to default to full unhook. |
| 14 | Too subtle or too fast feedback | iOS 17 underline | Correction mark visible for about one second, configurable up to "until next word"; a recent-corrections list for anything missed. |
| 15 | Suggestions that pull you out of your own writing | Cotypist (Gruber) | Ghost text appears after a pause, not mid-word; short by default; a per-app and a global "prediction off" that is one click away; a "quiet mode" that predicts only after punctuation. |
| 16 | Prediction outruns a fast typist | Cotypist | Do not show a mid-word completion unless the user paused. Render within 50 ms of the pause or not at all. |

---

## 2. Interaction design

### 2.1 How a correction is shown, and how it is undone

Showing it. Three options: silent; a brief mark near the caret; a mark that stays until the next word. iOS 17's permanent underline is the right idea but users say it vanishes too fast and is too subtle. On Windows we cannot draw inside the host's text; we can only draw an overlay at the caret rectangle (when the caret position is available) or do nothing.

Recommendation.
- Default: "Brief mark". A thin, 2 px, accent-coloured bar under the corrected word's approximate extent (estimated from caret height and word length), fading out over about 900 ms. No text, no icon. If the caret position is not available for this app, show nothing; the correction still goes into the recent list.
- Option: "Silent" and "Until next word".
- Option, off by default: a soft click sound on correction (some users prefer audio over visual; keep it short).
- Never flash the tray icon for a correction. It is too far from the eyes.

Undoing it. Three layers, all on by default.
1. Backspace right after. If the first key after a correction is Backspace, restore exactly what the user typed, including the separator they typed, and suppress that same correction for the rest of the session. The second Backspace deletes normally. Window: the very next key only, within 5 s. This is the Gboard/SwiftKey/Espanso convention and the one users already know. The Android Authority objection (it undoes a valid correction when you only wanted to fix spacing) is why the window is "next key only" and why the restored text keeps the separator; the user is left exactly where they were.
2. Hotkey "Undo last correction". Default Ctrl+Alt+Z (configurable). Works for the last 5 corrections in the current field, most recent first. Also offered with Shift to mean "undo and never correct this word again".
3. Tray > Recent corrections. Last 50 corrections across apps, newest first: original, result, app, time. Each row: Revert (if the field is still focused and the text is still there), "Don't correct this word", "Always correct this way". This is the Word lightning-bolt menu moved to the tray, and the safety net for a correction you only noticed later. In Incognito, this list is not kept.

The host app's own Ctrl+Z also works. Each correction is a few injected keystrokes, so Ctrl+Z in the host may revert only part of it (for example only the replacement, not the deletion). Insert corrections as one operation where possible (select the word, then type the replacement) so the host's undo stack sees one step. This needs testing per app; note it in Advanced as "Correction method: Backspace+type / Select+type".

### 2.2 Learning from reverts

How many reverts. iOS 17 learns after one. Gboard and SwiftKey learn silently from use. One revert can be a slip; two is intent. Recommendation: default 2 reverts of the same correction (same original, same replacement), any time span, then the word is learned as "keep as typed". The first revert already suppresses the correction for the session. Setting: 1 to 5.

Also learn the other way. If the user types an unknown word, does not revert it, and types it again 3 times (default), add it to the personal dictionary so it is never flagged or corrected. If the user manually fixes the same typo the same way 3 times, offer (toast) to add it as a correction. Both thresholds in Settings.

Capitalisation. Learn how the user capitalises a word (Thrall, BridgeControl, WoW). After 2 sightings, enforce that capitalisation only if "Fix capitalisation of learned names" is on (default on) and never inside code-like tokens.

Showing that it learned. A small toast at the bottom-right (Windows toast or own overlay), about 3 s: "Learned: "teh" stays as you type it. Undo". Click Undo to forget. Toasts are on by default for learning events only; corrections themselves never toast. Option to turn learning toasts off.

Learned words page. Table with search: word, kind (Keep as typed / Always correct to X / Name with capitalisation / Never predict), language guess, source (reverted twice / typed 3 times / imported / manual), count, last seen. Actions: edit, delete, convert kind, export CSV/JSON, import a plain text list (one word per line). Bulk import matters for the WoW and roleplay vocabulary: the user can drop in a names file once. Also "Import from folder": scan .txt/.md/.lua files for capitalised tokens and propose them (opt-in, local only).

### 2.3 Ghost text

What to show. Default: the completion of the current word plus up to 4 more words, cut at the end of the clause or sentence, whichever comes first. Never beyond the sentence end. Reasons: Arnold et al. show reading long suggestions costs more than it saves; Gruber and MacSparky describe long suggestions as intrusive; Cotypist and Copilot both let you take it word by word, which only matters if the suggestion is longer than one word. Setting "Suggestion length": One word / Short phrase (default) / To end of sentence.

Appearance. Same font and size as the host when known; otherwise estimate size from the caret height and use the system UI font. Colour: the host text colour at about 45 % opacity on light backgrounds, 55 % on dark; fallback mid-grey. No underline, no badge, no "Tab" hint (the Outlook complaint). Optional thin left border in the accent colour when "High-visibility ghost" is on. Clip to the field's right edge; if fewer than two words fit, do not show.

When it appears. Only when all of these hold:
- the caret is at the end of the text in the field (this is what makes the accept keys safe, see below);
- the user paused for the debounce time, default 300 ms (setting 150-800 ms), or just typed a separator and the model is confident about the next phrase;
- the model's confidence is above the threshold (expose as Low / Medium / High, default Medium);
- the app and field type are allowed (not password, not URL/search bar, not terminal, not code editor unless enabled);
- no host popup is open near the caret (best effort).
Mid-word completions only after a pause, never while keys keep coming. Target: the ghost appears within 50 ms of the pause or is skipped for this word.

How it disappears. Any key that is not an accept key hides it immediately and passes through normally. Mouse click, caret move, scroll, focus change, window move hide it. Idle timeout 8 s fades it out. Esc: passes through to the app and hides the ghost; it is not swallowed, because Esc in a dialog means "close" and we must not eat it. Option "Esc only dismisses ghost (swallowed)" off by default.

The accept gesture. The rule: take only keys that would do nothing in the host at that moment. Comparison:

| Key | Who uses it | Conflict in a system-wide tool | Verdict |
|---|---|---|---|
| Tab | Copilot, Gmail, Cotypist, Lightkey, Word | Moves focus in dialogs and web forms, indents in editors, completes in shells, cycles in chat apps. Raymond Chen's argument applies. | Offer as option, off by default. |
| Space | macOS, iOS | Space is the most typed key; a ghost appearing a moment before a Space causes accidental accepts. | No. |
| Double-tap Space | User's proposal; iOS uses it for "." | On Windows two spaces in a row are almost never wanted. The first Space passes through normally (and is the natural separator before a next-word suggestion). The second Space within 350 ms, while a ghost is visible, triggers accept: one Backspace removes the extra space, then the suggestion is inserted. No lag added, one brief flicker. Fails only for people who type two spaces after a period; give them a toggle. | Yes, on by default. |
| Right arrow | Outlook, macOS (secondary) | At the end of the text it is a no-op in every single-line field and at the end of a document. In multi-line editors at the end of a line that is not the last, it moves to the next line, but we only show the ghost when the caret is at the end of the whole text. | Yes, on by default, accepts whole suggestion. |
| Ctrl+Right | Copilot "accept next word" | Moves one word right; a no-op at end of text. Same safety argument. | Yes, on by default, accepts one word. |
| Ctrl+Space | IDE completion, IME toggle (CJK), Teams push-to-talk | Heavily used. | No. |
| End | - | No-op at end of text. | Optional alternative to Right arrow. |
| Backtick / custom key | Cotabby | Backtick is typed text. | Only as a user choice. |

Recommendation: Right arrow = accept all; Ctrl+Right = accept next word (remaining ghost stays and re-renders); double-tap Space = accept all; all three only while a ghost is visible and the caret is at the end of the text. Every key is remappable. Tab available as an opt-in. On a laptop without an easy Right arrow, double Space is the comfortable path, which is probably why the user suggested it.

Partial accept. Ctrl+Right takes the next word including its following space. The rest stays as ghost. After the last word, the ghost is gone. This is the Copilot model and it is what makes a multi-word suggestion safe to show: the user can take the good part and type over the rest.

Where it must be off by default. Terminals and consoles, code editors and IDEs (Cotypist's default too), browser address and search bars, spreadsheet cells (Excel has its own autocomplete), password fields, games, remote desktop and VM windows. Per-app override.

How others solve the rendering. Cotypist and Cotabby read the font via accessibility, Cotabby optionally via screen recording ([GitHub](https://github.com/FuJacob/cotabby)). GhostType and Universal Copilot use a borderless click-through overlay at the caret ([dev.to](https://dev.to/mk668a/i-built-ghosttype-copilot-style-ghost-text-completion-for-every-app-on-macos-1o16), [Devpost](https://devpost.com/software/universal-copilot)). Plume avoids the problem by using chips in a floating bar ([GitHub](https://github.com/b7s/plume)); that is the fallback to offer for apps where the caret cannot be found: a small chip bar anchored to the window's bottom-right, off by default.

Where the prediction comes from. This is a product decision with a privacy cost. A local n-gram or small local model is private and fast but weaker. BridgeControl (ChatGPT) would mean sending every sentence fragment to a cloud model: unacceptable as a default, and 0.5-2 s is too slow for ghost text anyway. Recommendation: local only for prediction; BridgeControl only for translation. If a local LLM is used later, it must be on-device (Cotypist, Cotabby, Plume all use llama.cpp-class models).

### 2.4 The translate hotkey (French to English via BridgeControl)

Scope of text. Two modes, both available: if there is a selection, translate the selection; if not, translate "the current sentence", meaning the text from the last sentence boundary (. ! ? newline, or start of field) up to the caret, taken from our own typed buffer for this field (or from UIA when available). The buffer approach works in every app; UIA is used to confirm when possible. DeepL's Windows app does the same split: Ctrl+C+C translates a selection into a popup, Ctrl+Shift+C+C replaces your own text in place ([DeepL support](https://support.deepl.com/hc/en-us/articles/360020613059-Use-DeepL-shortcuts-for-desktop-apps), [DeepL Windows](https://www.deepl.com/de/windows-app)).

Default hotkey. Ctrl+Alt+T, configurable. Shift added reverses direction (EN to FR). Direction auto-detect on by default: the engine's language scorer picks the source; the target is the other of the two configured languages.

Progress. Immediately on press: the text to be replaced is left untouched and a tiny caret-anchored pill "Translating..." appears (overlay, click-through), or if the caret is unknown, a toast. Esc cancels. After 4 s the pill adds "Esc to cancel". Timeout 10 s.

Replacing in place. Default "Replace directly" because the user asked for speed. Method: select the span (Shift+Left repeated N times is reliable in almost every control for short spans; UIA TextPattern select where available), then insert the translation by one paste (clipboard preserved and restored) so the host sees one undo step. Mode "Preview first": show the translation in the pill with Enter = replace, Esc = keep original; useful for long passages; off by default.

Undo. Backspace right after (same convention), Ctrl+Alt+Z, and the host's Ctrl+Z. The original text is kept in memory for the field until the field loses focus, so "Undo translation" from the tray also works.

If BridgeControl is offline. Never change the text. Show a toast "Translation unavailable: BridgeControl is not responding (127.0.0.1:port)" with Retry and Open settings. Tray icon shows a small warning badge until the next successful call or until dismissed. Optional: fall back to copying the source text to the clipboard so the user can paste it into a browser translator (off by default). Health check: a lightweight ping when the settings window opens and when the hotkey is pressed, never on a timer in the background.

What is sent. Only the selected text or the current sentence, plus a fixed instruction prompt. Nothing else from the field, no app name, no history. Show this in Privacy as "Last sent: 14 words to BridgeControl at 14:02".

### 2.5 On/off, status, per-app rules, pause

Global shortcut. Default Ctrl+Alt+K (configurable), toggles correction and prediction together. A second shortcut for "prediction only" toggle, default unset. Toggling shows a 1.5 s toast "Autocorrect off" / "on" with the current app named if a per-app rule applies.

Tray icon states. Filled icon = on. Outline icon = off. Icon with a pause glyph = paused (tooltip shows time remaining). Icon with a mask glyph = incognito. Icon with a small warning = engine problem (hook slow, BridgeControl down). Tooltip: "WinAutocorrect - On - Correcting in Discord" or "Off in this app (rule: games)".

Tray clicks. Left click: toggle on/off (fastest path, mirrors the shortcut). Right click: menu. Middle click: pause 1 hour. The menu:
- On / Off (checkbox)
- Pause for 15 min / 1 hour / until tomorrow (Grammarly has "Turn off for 1 hour")
- Off in <current app name> (adds a per-app rule)
- Incognito (no learning, no history)
- Recent corrections...
- Learned words...
- Translate selection now
- Settings... / Check engine health / Quit

Per-app rules. Match by executable path (Espanso's `filter_exec`, full Windows support), optionally by window title regex and by UIA control type. Each rule sets a mode: Off / Correct only / Predict only / Correct and predict, plus optional overrides (language, ghost length). "Pick a window" button in Settings fills the exe automatically, the same job as Espanso's `#detect#`.

Default rules shipped:
- Off: games (fullscreen D3D detection via SHQueryUserNotificationState plus a list), password managers (1Password, Bitwarden, KeePass, Enpass, Proton Pass), remote desktop and VMs (mstsc, VMware, VirtualBox, Parsec), banking apps if any are installed (user adds).
- Correct only, no prediction: browsers' address bars and search boxes (by UIA control type), spreadsheets.
- Off by default but one click to enable: terminals (Windows Terminal, cmd, PowerShell, conhost, mintty, Alacritty, WezTerm), IDEs and code editors (VS Code, Visual Studio, JetBrains, Sublime, Notepad++). Cotypist ships code editors off by default for the same reason.
- Everything else: Correct and predict.

Smart suggestions. If the user turns the tool off three times while the same app is in front, offer a toast: "Turn off in Discord always?" One click adds the rule.

Pause. "Pause for 1 hour" sets a timer; the tray icon shows it; the global shortcut resumes early. Pause also stops the hook from processing (it still runs, so resuming is instant) but when a game rule is active the hook is fully removed and reinstalled on focus change.

---

## 3. Settings window: full option list

Format: option - what it does - default. Pages follow the user's house style (sidebar, search, cards). Every option applies live. A dot marks changed-from-default.

### General
- Enable WinAutocorrect - master switch, same as the tray toggle - On
- Start with Windows - registers a Run entry for the current user - On
- Start paused - start with the hook idle until toggled - Off
- Show tray icon - hide only if a shortcut is configured - On
- Left-click on tray icon - Toggle / Open menu / Pause 1 h - Toggle
- Toast notifications - which events show a toast: learning events, state changes, errors - Learning + state + errors
- Toast position - corner - Bottom right
- Theme - Dark / Light / Follow Windows - Dark
- Language of this window - EN / FR - Follow Windows
- Check for updates - manual button plus optional weekly check (local GitHub release check, no telemetry) - Manual

### Correction
- Correct typos - replace a non-word with its single best candidate when the word is finished - On
- Correction confidence - Conservative / Balanced / Aggressive (controls edit distance and candidate gap) - Balanced
- Minimum word length to correct - shorter words are left alone - 3
- Capitalise first letter of a sentence - after . ! ? and a space, and at field start - On
- Capitalise "I" in English contexts - only when the sentence scores English - On
- Fix two initial capitals (THe -> The) - - On
- Fix accidental Caps Lock (tHIS -> This) and turn Caps Lock off - - On
- Fix doubled spaces - not when ghost text double-space is on and a ghost is showing - Off
- Fix transposed letters only (teh, adn) - a stricter sub-mode of typos - part of Balanced
- Smart apostrophes and quotes - typographic quotes; off because many apps and code need straight quotes - Off
- Correction mark - Silent / Brief (fade ~1 s) / Until next word - Brief
- Correction mark colour - accent colour - System accent
- Sound on correction - short click - Off
- Backspace right after a correction undoes it - - On
- Undo window - the undo applies only to the very next key, within this time - 5 s
- Correction method - Backspace+type / Select+type (for apps where undo stacks matter) - Backspace+type
- Never correct words containing - digits, mixed case, underscores, @, #, /, \, :, . (URL-like) - all on
- Never correct inside - quotes, backticks, code fences - On
- Never correct a word already typed unchanged in this field - - On
- Separators that finish a word - space, punctuation, Enter, Tab - default set

### Languages
- Languages in use - EN, FR (ordered, add more) - EN + FR
- Detection - Per word with sentence context (no manual mode) - On
- Preferred language when unsure - tie-breaker only - Follow keyboard layout
- English variant - US / UK / Canadian spelling - Canadian (open question for the user)
- French accents - repair missing accents when the word is otherwise unknown (ca -> ça, etre -> être) - On
- Accent repair of valid words by context (a/à, ou/où) - riskier; needs sentence context - Off
- French typography - non-breaking space before ; : ! ? and inside « » - Off
- Keyboard layout awareness - detect layout to know whether accents are easy to type - On
- Dictionaries - installed dictionaries, size, update button - Hunspell EN-CA, EN-US, FR

### Names & words
- Protected words (never corrected, never flagged) - list; add, edit, import, export - empty + auto-learned
- Learn new words automatically - add an unknown word after it is typed N times unchanged - On, N = 3
- Learn from reverts - keep a word as typed after N reverts of the same correction - On, N = 2
- Suppress a reverted correction for the rest of the session - - On
- Learn capitalisation of names - enforce the user's capitalisation after 2 sightings - On
- Custom corrections (always replace X with Y) - user list, like AutoCorrect entries - empty
- Offer to add a custom correction - after the same manual fix N times - On, N = 3
- Import from folder - scan text files for proper nouns and propose them (local only) - button
- Learned words - the review table (search, kind, source, count, delete, export) - view
- Reset learned data - with confirmation and automatic backup - button

### Prediction
- Show ghost text - - On
- Suggestion length - One word / Short phrase / To end of sentence - Short phrase
- Pause before suggesting - debounce - 300 ms
- Confidence - Low / Medium / High - Medium
- Suggest mid-word completions - only after a pause - On
- Suggest only after punctuation ("quiet mode") - - Off
- Accept whole suggestion with - Right arrow (and/or Tab, End) - Right arrow
- Accept next word with - Ctrl+Right - Ctrl+Right
- Double-tap Space accepts - with its interval - On, 350 ms
- Esc dismisses only (swallowed) - - Off
- Ghost opacity - 30-70 % - 50 %
- Match host font - when the app exposes it - On
- High-visibility ghost - accent left bar - Off
- Idle fade - hide after N seconds - 8 s
- Fallback chip bar - for apps where the caret cannot be found - Off
- Prediction source - Local model (choice of small/medium), never cloud - Local small
- Learn phrasing from my typing - personalisation on local data - On
- Off in - browsers' address/search bars, spreadsheets, terminals, code editors (list) - as listed

### Translation
- Translate hotkey - - Ctrl+Alt+T
- Reverse direction modifier - - Shift
- Source - Selection if any, else current sentence - that
- Direction - Auto-detect / Always FR->EN / Always EN->FR - Auto
- Replace mode - Replace directly / Preview first - Replace directly
- Show progress pill at caret - - On
- Timeout - - 10 s
- BridgeControl URL - - http://127.0.0.1:PORT (from BridgeControl config)
- Model name - passed to the OpenAI-compatible endpoint - from BridgeControl
- Style - Natural / Literal / Keep my tone - Natural
- Keep names and project words untouched - pass the protected list as "do not translate" - On
- When offline - Toast only / Toast + copy source to clipboard - Toast only
- Test connection - button with latency shown - button

### Apps
- Rules list - exe, title regex, control type, mode, overrides; drag to reorder; first match wins - default rules
- Pick a window - crosshair tool that fills exe and title - button
- Game detection - treat fullscreen D3D apps as games - On
- When a game is in front - Ignore keys / Remove the hook entirely - Remove the hook
- Offer a rule after 3 manual toggles in the same app - - On
- Default mode for unlisted apps - Correct and predict - that
- Field-type rules - password (always off, not editable), URL/search bar, spreadsheet cell, terminal - as in 2.5

### Shortcuts
- Toggle on/off - - Ctrl+Alt+K
- Toggle prediction only - - unset
- Pause 1 hour - - unset
- Undo last correction - - Ctrl+Alt+Z
- Undo and never correct this word - - Ctrl+Alt+Shift+Z
- Translate - - Ctrl+Alt+T
- Open recent corrections - - unset
- Add last word to protected list - - Ctrl+Alt+P
- Incognito toggle - - unset
- Conflict check - warns when a chosen shortcut is registered by Windows or another app - automatic

### Privacy & data
- What is stored - a plain-language card listing exactly which files exist and what is in them - info
- Keep recent corrections list - in memory only / also on disk (encrypted) / off - In memory only
- Recent list size - - 50
- Encrypt data files with Windows DPAPI (this user only) - - On
- Incognito mode - no learning, no recent list, no translation history - Off
- Auto-incognito in private browser windows - by window title (InPrivate, Incognito, Private Browsing) - On
- Never process in - password fields (locked on), password managers, banking list - On
- Banking and sensitive apps list - user list; also matches window titles containing bank names the user adds - empty
- Network - "This app talks only to BridgeControl at 127.0.0.1 when you press the translate hotkey. Nothing else, ever." plus a counter: requests today, words sent, last time - info
- Translation history - keep last N translations for undo and review - Off
- Export all my data - JSON/CSV to a folder - button
- Delete all my data - with confirmation - button
- Crash reports - saved locally only, never sent - On (local)

### Advanced
- Engine health - hook callback time (avg, max), queue depth, memory, model load time - live view
- Auto-disable if the hook is slow - threshold - 1 ms sustained
- Hook mode - Low-level keyboard hook / Raw Input monitor (if implemented later) - Low-level hook
- Text injection - SendInput Unicode / Clipboard paste for long text - Auto
- Preserve clipboard around paste - - On
- Caret location source - UIA then GetGUIThreadInfo then estimate - Auto
- Debounce after focus change - ignore the first N ms after a window switch - 100 ms
- Reset word buffer on - mouse click, arrow keys, focus change, modifier keys - all on
- Dictionaries folder, data folder - open in Explorer - buttons
- Logging - Off / Errors / Debug (debug never logs typed text) - Errors
- Open settings file - the TOML/JSON on disk - button
- Restore defaults for this page / all pages - - buttons

---

## 4. Privacy and trust

What is sensitive. A system-wide keyboard hook sees everything: passwords, bank numbers, private messages. Any file that persists typed text is a keystroke log and would be the first thing a security tool or a thief looks for. Espanso's community says expanders "function like keyloggers" and that is a trust cost even when nothing is stored ([ItsFOSS](https://itsfoss.com/espanso)). Grammarly needs a whole page to say it is not a keylogger ([Grammarly support](https://support.grammarly.com/hc/en-us/articles/360003816032-Is-Grammarly-a-keylogger)).

What to store. Recommendation, strict by default:
- Never store raw keystrokes or field text. The typed-word buffer lives in memory, covers only the current field, and is cleared on focus change, click, or arrow key.
- Store: settings; the personal dictionary and protected words; learned corrections with counters (original -> replacement, count, last seen); word and bigram frequencies for personalisation (words, not sentences; cap the table and drop rare entries); per-app rules. These files contain vocabulary, so they still reveal names and projects. Encrypt them.
- Recent corrections (50 pairs of single words) default to memory only.
- Translation history off by default.
- Debug logs never contain typed text, even at Debug level. Log word lengths and timings instead.

Encryption at rest. Use Windows DPAPI, user scope: `CryptProtectData` without the local-machine flag, so only the same Windows account can decrypt, and only on this machine ([CryptProtectData](https://learn.microsoft.com/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata)). The `windows-dpapi` crate wraps it; it uses the older `winapi` bindings, so calling `CryptProtectData` through `windows-sys` directly is the cleaner choice ([docs.rs](https://docs.rs/windows-dpapi)). Be honest in the UI about what DPAPI gives: protection against another user account, a copied disk, or a backup; not against malware running as this user. Keep the export function unencrypted-on-request so the user owns their data in plain JSON when they ask for it.

Excluding password fields and banking apps.
- UIA `IsPassword` on the focused element is the primary signal ([IUIAutomationElement::get_CurrentIsPassword](https://learn.microsoft.com/en-us/windows/desktop/api/UIAutomationClient/nf-uiautomationclient-iuiautomationelement-get_currentispassword)); browsers set it for `<input type=password>`. Also check the classic `ES_PASSWORD` style on Win32 edit controls. When the focused element is unknown and the window belongs to a browser, treat fields whose UIA name contains "password", "mot de passe", "PIN", "code" as protected.
- Default off list of password managers (see 2.5). User list for banking apps and sites by exe and window-title keyword; the tool is fully off there, including the buffer.
- Auto-incognito in private browser windows by title.
- Cotypist goes one step further and strips strings that look like passwords or API keys before anything is stored ([cotypist.app](https://cotypist.app/)). Do the same: never learn a "word" with 16+ characters mixing cases, digits and symbols.

Incognito toggle. Tray and shortcut. Correction and prediction keep working from existing knowledge; nothing is learned, no recent list, no translation history, no counters. Icon shows a mask. Auto-exit after a configurable time (off by default) so it is not forgotten.

What is sent to BridgeControl, and when. Only on the translate hotkey. Only the selection or the current sentence and a fixed system prompt. Over loopback to BridgeControl, which then proxies to ChatGPT, so the text does leave the machine. Say this plainly in the Privacy page and in the first-run screen: "Translation uses your BridgeControl server, which sends the text to ChatGPT. Nothing else ever leaves this computer." Show counters. Offer a "do not translate" pass-through of protected words so names and project words are not sent as content to be changed (they are still sent as part of the sentence).

How to make the user trust it.
1. Open source on GitHub, like the user's other projects. The hook code should be short and readable.
2. First-run screen in plain words: what it reads, what it keeps, what it sends, with the three files it will create named.
3. The Privacy page is a live dashboard: files on disk with sizes and a "show me" button; network requests today; last request time; a big Incognito switch.
4. No telemetry, no update server calls without asking, no crash upload.
5. "Pause" and "Off" are always one click and one shortcut away and the icon state is unmistakable.
6. Behaviour is predictable: only the last word, only non-words, Backspace always undoes.
7. A visible engine-health line proves it is not what makes the PC slow.
8. Sign the executable if feasible; Windows Defender and SmartScreen treat an unsigned app with a global keyboard hook with suspicion, and the user should not have to click through warnings.

---

## 5. What would make it clearly better than the iPhone keyboard

The iPhone keyboard's known weaknesses (section 1.11): wrong-language corrections for bilingual users, mangled names, changes far back in the sentence, an underline too subtle to notice, learning you cannot inspect or edit, and no per-app control. Ten features, ranked by value divided by effort (1 = best ratio):

1. Backspace undo + revert learning + "learned" toast. Low effort, huge trust. Users already know the gesture from Gboard and SwiftKey.
2. Per-word bilingual EN/FR handling with no language mode. Medium effort (two dictionaries, a scorer, sentence context). This is the single biggest complaint about iOS for bilingual users and the thing SwiftKey users praise most.
3. Names and invented words are sacred. Capitalisation, mixed case, digits, URL-like tokens, and anything typed twice are never touched; bulk import of a names file; learn capitalisation. Low to medium effort, prevents the most embarrassing failures (WoW lore, roleplay names, project names).
4. "Only the word you just finished." A policy, not a feature; near-zero effort; removes the iOS 17 "it changed something three words back" rage.
5. Learned words page with search, kinds, sources and export. Low effort. iOS has nothing but a full reset.
6. Translate the current sentence in place, with undo, through BridgeControl. Low to medium effort since the server exists. No phone keyboard does this well inline.
7. Per-app rules with a default off list (games, terminals, IDEs, password fields, password managers) and "Pause 1 hour". Low effort. Makes the tool safe to leave running.
8. French accent repair for words typed without accents, layout-aware. Medium effort. Very valuable for a French typist on a non-French layout; depends on which layout the user has (open question).
9. Ghost text accepted only by keys that would otherwise do nothing (Right, Ctrl+Right, double Space), short by default, after a pause, with word-by-word accept. High effort (caret location, overlay, model) but the headline feature and the thing nothing on Windows does today.
10. Visible, measurable zero-lag with self-protection: hook time in the UI, auto-disable if slow, full unhook in games. Medium effort. This is what every competitor is attacked for in reviews.

Two more worth noting but below the line: a recent-corrections list in the tray (cheap, add it with 1), and a "quiet mode" for prediction (predict only after punctuation) for the Gruber-type writer who finds suggestions intrusive.

---

## 6. Open questions for the user

1. Keyboard layout: Canadian French (CSA), Canadian Multilingual, US, or French AZERTY? This decides how accent repair should behave and which keys are easy.
2. English variant: Canadian, US or UK spelling? (colour/color, centre/center).
3. Correction mark: is a brief under-caret bar wanted at all, or is silent + Backspace undo preferred?
4. Default accept keys: Right arrow plus double Space as proposed, or do you want Tab anyway in apps where it is safe?
5. Prediction source: a local n-gram model (tiny, fast, weaker) first, or a small local LLM (hundreds of MB to a few GB, GPU helps) from the start? Never BridgeControl for prediction, unless you accept that every fragment goes to ChatGPT.
6. Should translation output be plain replacement, or should it keep your original in the clipboard for quick comparison?
7. Which apps should be in your personal off list from day one (games, Discord during raids, specific tools)?
8. Should "Learned words" and settings sync anywhere (a git repo, a folder), or stay strictly local?
9. Is French typography (non-breaking space before ; : ! ?) wanted, or does it break too many chats and code?
10. Is a local learning toast acceptable, or should the tool be completely silent except for the tray icon?

---

## 7. Sources

Windows and Microsoft
- https://support.microsoft.com/en-US/accessibility/windows/enable-text-suggestions-in-windows
- https://www.thewindowsclub.com/enable-text-prediction-for-hardware-keyboard-windows-10
- https://windowsdigitals.com/?p=813
- https://elevenforum.com/t/turn-on-or-off-autocorrect-misspelled-words-in-windows-11.9982/post-213351
- https://learn.microsoft.com/en-us/answers/questions/3997472/problem-with-text-suggestions-from-windows
- https://learn.microsoft.com/en-us/answers/questions/5651982/autocorrect
- https://techcommunity.microsoft.com/t5/windows-11/something-changed-with-spelling-and-grammar-checking/m-p/3965109
- https://support.microsoft.com/en-US/Outlook/use-text-predictions-in-outlook-for-windows
- https://learn.microsoft.com/en-us/answers/questions/5855470/love-auto-suggestion-do-not-like-the-tab-flashing
- https://support.microsoft.com/en-us/Word/autocorrect-options
- https://techcommunity.microsoft.com/t5/word/fixing-word-autocorrect/m-p/670868/highlight/true
- https://support.microsoft.com/en-us/support/known-issues/microsoft-editor-proofing-or-spellcheck-languages-change-unexpectedly-in-new-outlook-for-windows
- https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc
- https://devblogs.microsoft.com/oldnewthing/20061109-01/?p=29073
- https://learn.microsoft.com/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata
- https://docs.rs/windows-dpapi
- https://learn.microsoft.com/en-us/windows/desktop/api/UIAutomationClient/nf-uiautomationclient-iuiautomationelement-get_currentispassword
- https://support.microsoft.com/en-us/topic/how-to-use-undo-autocorrect-on-backspace-8fe9c0f2-03f4-44fd-8b57-385bf0580593

Grammarly, LanguageTool, Lightkey, PhraseExpress, Typing Assistant
- https://support.grammarly.com/hc/en-us/articles/4406998780813
- https://support.grammarly.com/hc/en-us/articles/360003816032-Is-Grammarly-a-keylogger
- https://support.grammarly.com/hc/en-us/articles/4410364740877-Grammarly-overlaps-my-text-or-text-area
- https://www.grammarly.com/privacy
- https://forum.formlabs.com/t/strange-conflict-between-preform-and-grammarly/34966
- https://forum.obsidian.md/t/inconsistent-popup-from-grammarly-desktop-app-on-windows/72797
- https://forums.zotero.org/discussion/124426/grammarly-desktop-application-not-working-with-zotero
- https://forum.shotcut.org/t/shotcut-is-running-very-slowly-with-grammarly/32087
- https://redlib.hbubli.cc/r/Grammarly/comments/1j73dch/macos_horrible_performance_issues/mj1kyxa
- https://www.wps.com/office-quick-solution/office-app-problems/fix-microsoft-office-freezing-caused-by-grammarly-on-windows-11/
- https://discussion.enpass.io/topic/28120-block-grammarly-for-windows-from-being-triggered-in-enpass/
- https://www.g2.com/products/grammarly
- https://forum.languagetool.org/t/languagetool-for-desktop-major-bug/8704
- https://help.languagetool.org/en/articles/311198-languagetool-for-windows-cannot-be-installed-using-the-provided-appinstaller-file
- https://www.g2.com/products/languagetool
- https://lightkey.io/
- https://www.lightkey.io/predictive-text-in-microsoft-office
- https://www.lightkey.io/post/how-to-reactivate-lightkey-in-outlook
- https://www.g2.com/products/lightkey/reviews
- https://www.producthunt.com/products/lightkey-predictive-typing-for-windows/reviews
- https://findstack.com/products/lightkey/reviews
- https://g2.com/products/phrase-express/reviews
- https://www.softpedia.com/reviews/windows/PhraseExpress-57658.shtml
- https://alternativeto.net/software/typing-assistant-by-sumit-software-/about
- https://www.proz.com/translation-articles/articles/4195/1/edit
- https://www.pressreader.com/usa/the-guardian-usa/20181207/282252371606648

Espanso and AutoHotkey
- https://espanso.org/docs/configuration/options/
- https://espanso.org/docs/configuration/app-specific-configurations/
- https://itsfoss.com/espanso
- https://www.autohotkey.com/boards/viewtopic.php?p=569195
- https://github.com/kunkel321/AutoCorrect2
- https://steamcommunity.com/app/2073850/discussions/0/7119694909421560880

Cotypist and the local-LLM newcomers
- https://cotypist.app/
- https://daringfireball.net/linked/2026/06/18/cotypist
- https://www.macsparky.com/blog/2026/05/cotypist-brings-smart-autocomplete-to-every-mac-app/
- https://www.hyperwriteai.com/blog/cotypist-review
- https://macstories.net/sponsored/cotypist-smart-autocomplete-for-your-whole-mac-sponsor/
- https://github.com/FuJacob/cotabby
- https://dev.to/mk668a/i-built-ghosttype-copilot-style-ghost-text-completion-for-every-app-on-macos-1o16
- https://github.com/b7s/plume
- https://devpost.com/software/universal-copilot
- https://dev.to/snss5312/i-built-textrecast-a-local-windows-writing-assistant-with-net-and-an-slm-51gi

Apple
- https://support.apple.com/guide/mac-help/mchlp2299
- https://appleinsider.com/inside/macos-sonoma/tips/how-to-use-or-disable-inline-predictive-text-in-macos-sonoma
- https://eshop.macsales.com/blog/87830-how-to-use-inline-predictive-text-to-speed-up-typing-in-macos-sonoma/
- https://www.macstories.net/stories/ios-and-ipados-17-the-macstories-review/9
- https://www.macrumors.com/guide/ios-17-keyboard
- https://forums.macrumors.com/threads/ios-17-whats-new-with-autocorrect-dictation-and-the-keyboard.2397090/page-4
- https://discussions.apple.com/thread/255409530?page=2
- https://forums.macrumors.com/threads/autocorrect-not-improved.2403043/page-2
- https://forums.macrumors.com/threads/french-autocorrect-taking-over.2245906
- https://discussions.apple.com/thread/8257667?page=1
- https://discussions.apple.com/thread/255193442
- https://support.apple.com/bn-in/guide/iphone/iph6d01d862/14.0
- https://www.cultofmac.com/501494/how-to-remove-embarrassing-word-suggestions-from-the-ios-keyboard/
- https://support.apple.com/104995
- https://support.apple.com/guide/mac-help/mchldcd6c260

Gboard and SwiftKey
- https://9to5google.com/2020/08/10/gboard-undo-autocorrect-smart-completion/
- https://www.androidauthority.com/gboard-tap-to-undo-auto-corrections-3604970
- https://forums.macrumors.com/threads/multi-lingual-keyboard.2022871/
- https://r1.community.samsung.com/t5/galaxy-s/auto-correct-on-samsung-s8-plus-keyboard/td-p/530122
- https://discuss.grapheneos.org/d/10592-cant-make-multilingual-typing-work-enfr

Copilot, Gmail, DeepL
- https://docs.github.com/en/copilot/reference/keyboard-shortcuts
- https://code.visualstudio.com/docs/editing/ai-powered-suggestions.md
- https://github.com/orgs/community/discussions/12426
- https://support.google.com/mail/answer/9116836
- https://www.neowin.net/news/google-io-2018-gmail-will-get-smart-compose-later-this-month
- https://arxiv.org/abs/1906.00080
- https://support.deepl.com/hc/en-us/articles/360020613059-Use-DeepL-shortcuts-for-desktop-apps
- https://www.deepl.com/de/windows-app

Research papers
- https://iis.seas.harvard.edu/papers/arnold20predictive.pdf
- https://hal.archives-ouvertes.fr/hal-03172202/file/Device_vs__Word_Suggestions__CHI_Version_-2.pdf
- https://media.suub.uni-bremen.de/bitstream/elib/7008/1/Putze_Platform%20for%20studying%20Self-repairing%20auto-correction_2020_accepted-version_PDF-A.pdf
- https://graphicsinterface.org/proceedings/gi2022/gi2022-16
- https://vvise.iat.sfu.ca/user/data/papers/autocorrectpersonality.pdf

Uncertainties worth flagging
- Whether a WH_KEYBOARD_LL hook by itself is flagged by Vanguard or Easy Anti-Cheat is not established; only AHK-in-general blocking is reported. The default to fully unhook in games is a precaution.
- The exact Windows 10 22H2 behaviour of the built-in autocorrect per app is community-reported, not documented by Microsoft.
- Caret position and font are not available in every app; the ghost-text design assumes a fallback to "no ghost" in those apps. The engine note should confirm which apps expose what.
- DeepL's current Windows replace-in-place behaviour is from its marketing pages, not tested.
