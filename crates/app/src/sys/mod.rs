//! The Windows layers: the hooks, the layout learner, SendInput, the context thread and UIA,
//! the hotkey thread, autostart, single instance, DPAPI, QPC, the WoW strip grab. Each file says which reference
//! it was copied from (spikes/keys, spikes/context, Mosaic, WowHelper).

pub mod autostart;
pub mod bubble;
pub mod context;
pub mod download;
pub mod notice;
pub mod hook;
pub mod hotkey;
pub mod http;
pub mod inject;
pub mod layout;
pub mod process;
pub mod qpc;
pub mod secret;
pub mod single;
pub mod uia;
pub mod update;
pub mod window;
pub mod wowcap;
