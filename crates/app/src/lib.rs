//! WinAutocorrect, the resident app (docs/APP.md, docs/M2-PLAN.md): a low-level keyboard hook
//! feeds decoded keys to the engine thread, which runs the `typing::Machine` over them, asks
//! the correction engine (`crates/engine`) at each letter, and injects the correction at the
//! word boundary with `SendInput` while the hook holds the keys that arrive meanwhile. A
//! context thread (UI Automation) says what kind of field has the focus, and a tray icon is
//! the control.
//!
//! Pure modules first (tested anywhere), then the Windows layers (WowHelper's split).

pub mod apps;
pub mod compose;
pub mod data;
pub mod log;
pub mod settings;
pub mod sim;
pub mod stats;
pub mod store;
pub mod typing;
pub mod wowlink;
pub mod wownames;

pub mod icon;

#[cfg(windows)]
pub mod sys;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod core;
#[cfg(windows)]
pub mod second_look;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod ui;
