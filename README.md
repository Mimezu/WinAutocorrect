# WinAutocorrect

A Windows tray app that fixes typos, missing French accents and capitals as you type, in English and French, in any app. It never touches names or acronyms, learns from your undos, and stays out of games. Working name.

- **Spec:** [docs/SPEC.md](docs/SPEC.md). The app: [docs/APP.md](docs/APP.md). The engine: [docs/ENGINE.md](docs/ENGINE.md). WoW chat: [docs/WOW-LINK.md](docs/WOW-LINK.md).
- **Run (dev):** `cargo build --release -p winautocorrect`, then `target\release\WinAutocorrect.exe` from the repo root (it finds `data\build\bin`).
- **Data:** built by `tools/data/build_all.py` into `data/build/` (not in git), then `cargo run --release -p engine --bin build-data`. Sources and licenses: `data/licenses/`.
- **Install on another PC:** copy `WinAutocorrect.exe` anywhere and run it; the tray menu's **Download data…** (or `WinAutocorrect.exe --download-data`) fetches the engine data (30.7 MB) from this repo's [`data` release](https://github.com/Mimezu/WinAutocorrect/releases/tag/data) into `%LOCALAPPDATA%\WinAutocorrect\data`.
- **Tests:** `cargo test --workspace`; engine quality: `target\release\eval` (see docs/research/M1-eval.md).

Layout: `crates/engine` (the pure correction engine), `crates/app` (the resident app and settings window), `addons/WinAutocorrectLink` (the WoW addon), `tools/` (data pipeline), `spikes/` (M0 measurements), `docs/`.
