# WinAutocorrect

A Windows tray app that fixes typos, missing French accents and capitals as you type, in English and French, in any app. It never touches names or acronyms, learns from your undos, and stays out of games. Working name.

## Get it

1. Download **[WinAutocorrect.exe](https://github.com/Mimezu/WinAutocorrect/releases/latest/download/WinAutocorrect.exe)** (Windows 10/11, 64-bit; one file, no installer).
2. Put it anywhere (for example `%LOCALAPPDATA%\Programs\WinAutocorrect\`) and run it. Windows may warn that the publisher is unknown (the exe is not signed): **More info › Run anyway**.
3. On its first start it downloads its dictionaries by itself (about 47 MB, once, from this repo's [`data` release](https://github.com/Mimezu/WinAutocorrect/releases/tag/data)) into `%LOCALAPPDATA%\WinAutocorrect\data`, then starts correcting. A purple check appears in the tray.
4. Then, in the background, it downloads the sentence model (about 620 MB, once, into `%LOCALAPPDATA%\WinAutocorrect\sentence`): a small language model (Qwen3-0.6B through llama.cpp) that re-reads each word with the words after it (their / there, it start → starts) and suggests the next word. It runs on the graphics card through Vulkan, or on the processor when there is none. The Visual C++ runtime it needs comes with it. A notification says when it is ready; `WinAutocorrect.exe --check-sentence` says where it runs and how fast.
5. It starts with Windows by itself, hidden in the tray; **Settings › General › Start with Windows** turns that off.
6. It updates itself: new versions are checked for every 6 hours and installed when you are away from the keyboard (never during a game). The tray menu's **Check for updates** does it now; **Settings › Privacy & data › Update automatically** turns it off.

Both downloads resume where they stopped and are checked (SHA-256) before use. Turn them off in **Settings › Privacy & data › Download automatically**; the tray menu's **Download data…** or `WinAutocorrect.exe --download-data` does them by hand.

World of Warcraft chat: install the **WinAutocorrectLink** addon from the same release (unzip into `Interface\AddOns`), then turn on **Apps › World of Warcraft › Correct via link** ([docs/WOW-LINK.md](docs/WOW-LINK.md)).

## Develop

- **Spec:** [docs/SPEC.md](docs/SPEC.md). The app: [docs/APP.md](docs/APP.md). The engine: [docs/ENGINE.md](docs/ENGINE.md). WoW chat: [docs/WOW-LINK.md](docs/WOW-LINK.md).
- **Run (dev):** `cargo build --release -p winautocorrect`, then `target\release\WinAutocorrect.exe` (an exe still in this repo's `target` finds `data\build\bin`).
- **Data:** built by `tools/data/build_all.py` into `data/build/` (not in git), then `cargo run --release -p engine --bin build-data`. Sources and licenses: `data/licenses/`. Publish a new package with `pack-data`, then `gh release upload data target/data-package/* --clobber`. The sentence model's package: `python tools/release/stage_sentence.py` (llama.cpp b12774 DLLs, the model, the Visual C++ runtime, the licenses into `target/sentence-stage`), then `pack-data --sentence target/sentence-stage` into the same folder.
- **Release the app:** `cargo build --release -p winautocorrect --bin WinAutocorrect` (the C runtime is linked statically, `.cargo/config.toml`), then `gh release create vX.Y.Z target/release/WinAutocorrect.exe target/WinAutocorrectLink.zip --latest` (the `data` release is never Latest).
- **Tests:** `cargo test --workspace`; engine quality: `target\release\eval` (see docs/research/M1-eval.md).

Layout: `crates/engine` (the pure correction engine), `crates/app` (the resident app and settings window), `addons/WinAutocorrectLink` (the WoW addon), `tools/` (data pipeline), `spikes/` (M0 measurements), `docs/`.
