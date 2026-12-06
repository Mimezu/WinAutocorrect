# WinAutocorrect

A Windows tray app that fixes typos, missing French accents and capitals as you type, in English and French, in any app. It never touches names or acronyms, learns from your undos, and stays out of games. Working name.

## Get it

1. Download **[WinAutocorrect.exe](https://github.com/Mimezu/WinAutocorrect/releases/latest/download/WinAutocorrect.exe)** (Windows 10/11, 64-bit; one file, no installer).
2. Put it anywhere (for example `%LOCALAPPDATA%\Programs\WinAutocorrect\`) and run it. Windows may warn that the publisher is unknown (the exe is not signed): **More info › Run anyway**.
3. On its first start it downloads its dictionaries by itself (about 31 MB, once, from this repo's [`data` release](https://github.com/Mimezu/WinAutocorrect/releases/tag/data)) into `%LOCALAPPDATA%\WinAutocorrect\data`, then starts correcting. A purple check appears in the tray. Turn this off in **Settings › Privacy & data › Download automatically**; the tray menu's **Download data…** or `WinAutocorrect.exe --download-data` does it by hand.
4. Optional: **Settings › General › Start with Windows**.

World of Warcraft chat: install the **WinAutocorrectLink** addon from the same release (unzip into `Interface\AddOns`), then turn on **Apps › World of Warcraft › Correct via link** ([docs/WOW-LINK.md](docs/WOW-LINK.md)).

## Develop

- **Spec:** [docs/SPEC.md](docs/SPEC.md). The app: [docs/APP.md](docs/APP.md). The engine: [docs/ENGINE.md](docs/ENGINE.md). WoW chat: [docs/WOW-LINK.md](docs/WOW-LINK.md).
- **Run (dev):** `cargo build --release -p winautocorrect`, then `target\release\WinAutocorrect.exe` (an exe still in this repo's `target` finds `data\build\bin`).
- **Data:** built by `tools/data/build_all.py` into `data/build/` (not in git), then `cargo run --release -p engine --bin build-data`. Sources and licenses: `data/licenses/`. Publish a new package with `pack-data`, then `gh release upload data target/data-package/* --clobber`.
- **Release the app:** `cargo build --release -p winautocorrect --bin WinAutocorrect` (the C runtime is linked statically, `.cargo/config.toml`), then `gh release create vX.Y.Z target/release/WinAutocorrect.exe WinAutocorrectLink.zip --latest`.
- **Tests:** `cargo test --workspace`; engine quality: `target\release\eval` (see docs/research/M1-eval.md).

Layout: `crates/engine` (the pure correction engine), `crates/app` (the resident app and settings window), `addons/WinAutocorrectLink` (the WoW addon), `tools/` (data pipeline), `spikes/` (M0 measurements), `docs/`.
