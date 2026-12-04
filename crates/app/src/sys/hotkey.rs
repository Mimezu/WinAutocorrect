//! System-wide hotkeys (Mosaic's `sys/hotkey.rs`): a dedicated thread owns the registrations
//! (`RegisterHotKey` posts WM_HOTKEY to the registering thread's queue) and forwards presses
//! through a callback; re-registration is requested by posting it a message. A registration
//! failure is reported, never silent (SPEC §9). `capture` is the settings window's recorder:
//! egui key events in, a shortcut out (mouse buttons left out: not for a typing app).
//! Pure parts (tested): `parse`, `capture`, `clipboard_recording_event`.

use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_REREGISTER: u32 = WM_APP + 7;

/// The id of the toggle shortcut (`Settings::hotkey_toggle`).
pub const ID_TOGGLE: i32 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum Capture {
    Cancel,
    Clear,
    Set(String),
}

/// egui-winit consumes clipboard key-downs before emitting Key events. While recording,
/// preserve these keys (even with an empty/image clipboard) without reading the clipboard.
pub fn clipboard_recording_event(key: &winit::keyboard::Key, physical: winit::keyboard::PhysicalKey, pressed: bool, repeat: bool, modifiers: egui::Modifiers) -> Option<egui::Event> {
    use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
    let key = match key {
        Key::Character(s) if s.eq_ignore_ascii_case("v") => egui::Key::V,
        Key::Character(s) if s.eq_ignore_ascii_case("c") => egui::Key::C,
        Key::Character(s) if s.eq_ignore_ascii_case("x") => egui::Key::X,
        Key::Named(NamedKey::Insert) => egui::Key::Insert,
        Key::Character(s) if !s.is_ascii() => match physical {
            PhysicalKey::Code(KeyCode::KeyV) => egui::Key::V,
            PhysicalKey::Code(KeyCode::KeyC) => egui::Key::C,
            PhysicalKey::Code(KeyCode::KeyX) => egui::Key::X,
            _ => return None,
        },
        _ => return None,
    };
    if !pressed || !(modifiers.ctrl || modifiers.command || (modifiers.shift && key == egui::Key::Insert)) {
        return None;
    }
    Some(egui::Event::Key { key, physical_key: None, pressed, repeat, modifiers })
}

/// Modifier key-downs are real egui events too. Wait for a non-modifier key, ignore key
/// repeat, and only accept combinations the native registrar supports.
pub fn capture(events: &[egui::Event]) -> Option<Capture> {
    use egui::Key;
    events.iter().find_map(|event| {
        let egui::Event::Key { key, pressed: true, repeat: false, modifiers: m, .. } = event else { return None };
        if matches!(key, Key::ControlLeft | Key::ControlRight | Key::ShiftLeft | Key::ShiftRight | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight) {
            return None;
        }
        if *key == Key::Escape {
            return Some(Capture::Cancel);
        }
        if matches!(key, Key::Delete | Key::Backspace) && !(m.ctrl || m.alt || m.shift || m.mac_cmd) {
            return Some(Capture::Clear);
        }
        let mut combo = String::new();
        for (on, name) in [(m.ctrl, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift"), (m.mac_cmd, "Win")] {
            if on {
                combo.push_str(name);
                combo.push('+');
            }
        }
        combo.push_str(key.name());
        parse(&combo).map(|_| Capture::Set(combo))
    })
}

struct State {
    thread: u32,
    wanted: Vec<(i32, String)>,
    /// (id, shortcut, error) for the last registration round
    status: Vec<(i32, String, Option<String>)>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
type Callback = Box<dyn Fn(i32) + Send + Sync>;
type StatusCallback = Box<dyn Fn(&[(i32, String, Option<String>)]) + Send + Sync>;
static ON_PRESS: OnceLock<Callback> = OnceLock::new();
static ON_STATUS: OnceLock<StatusCallback> = OnceLock::new();

/// "Ctrl+Alt+B" -> (modifiers, virtual key). Letters, digits, F1-F24, Space, Insert, Home, PageUp...
pub fn parse(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut vk = None;
    for part in s.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" | "meta" => mods |= MOD_WIN,
            k => {
                let up = k.to_ascii_uppercase();
                vk = Some(if up.len() == 1 && up.chars().all(|c| c.is_ascii_alphanumeric()) {
                    up.as_bytes()[0] as u32
                } else if let Some(n) = up.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
                    VK_F1.0 as u32 + n - 1
                } else {
                    match k {
                        "space" => VK_SPACE.0 as u32,
                        "insert" | "ins" => VK_INSERT.0 as u32,
                        "home" => VK_HOME.0 as u32,
                        "end" => VK_END.0 as u32,
                        "pageup" | "pgup" => VK_PRIOR.0 as u32,
                        "pagedown" | "pgdn" => VK_NEXT.0 as u32,
                        "pause" => VK_PAUSE.0 as u32,
                        "`" | "backquote" => VK_OEM_3.0 as u32,
                        _ => return None,
                    }
                });
            }
        }
    }
    // a global shortcut without a modifier would swallow that key in every app
    if mods == MOD_NOREPEAT && !matches!(vk, Some(v) if (VK_F1.0 as u32..=VK_F24.0 as u32).contains(&v) || v == VK_PAUSE.0 as u32) {
        return None;
    }
    Some((mods, vk?))
}

/// Start the hotkey thread (once). `on_press(id)` and `on_status(round)` run on that thread.
pub fn start(on_press: impl Fn(i32) + Send + Sync + 'static, on_status: impl Fn(&[(i32, String, Option<String>)]) + Send + Sync + 'static) {
    if STATE.get().is_some() {
        return;
    }
    if ON_PRESS.set(Box::new(on_press)).is_err() || ON_STATUS.set(Box::new(on_status)).is_err() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || unsafe {
            let mut msg = MSG::default();
            // create the thread's message queue before announcing it
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            let _ = tx.send(GetCurrentThreadId());
            let mut registered: Vec<i32> = vec![];
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                match msg.message {
                    WM_HOTKEY => {
                        if let Some(cb) = ON_PRESS.get() {
                            cb(msg.wParam.0 as i32);
                        }
                    }
                    WM_REREGISTER => {
                        for id in registered.drain(..) {
                            let _ = UnregisterHotKey(None, id);
                        }
                        let Some(st) = STATE.get() else { continue };
                        let wanted = st.lock().map(|s| s.wanted.clone()).unwrap_or_default();
                        let mut status = vec![];
                        for (id, keys) in wanted {
                            if keys.trim().is_empty() {
                                continue;
                            }
                            let err = match parse(&keys) {
                                None => Some("not a valid shortcut (needs Ctrl, Alt, Shift or Win)".to_string()),
                                Some((m, vk)) => match RegisterHotKey(None, id, m, vk) {
                                    Ok(()) => {
                                        registered.push(id);
                                        None
                                    }
                                    Err(_) => Some("already used by another app".to_string()),
                                },
                            };
                            status.push((id, keys, err));
                        }
                        if let Ok(mut s) = st.lock() {
                            s.status = status.clone();
                        }
                        if let Some(cb) = ON_STATUS.get() {
                            cb(&status);
                        }
                    }
                    _ => {}
                }
            }
        })
        .expect("hotkey thread");
    let thread = rx.recv().unwrap_or(0);
    let _ = STATE.set(Mutex::new(State { thread, wanted: vec![], status: vec![] }));
    // (a `set` that came before the thread existed is applied now)
    if let Some(keys) = EARLY.lock().ok().and_then(|mut e| e.take()) {
        set(keys);
    }
}

/// Shortcuts asked for before `start` ran.
static EARLY: Mutex<Option<Vec<(i32, String)>>> = Mutex::new(None);

/// Replace the registered shortcuts: (id, "Ctrl+Alt+B"); empty strings are skipped.
pub fn set(keys: Vec<(i32, String)>) {
    let Some(st) = STATE.get() else {
        if let Ok(mut e) = EARLY.lock() {
            *e = Some(keys);
        }
        return;
    };
    let thread = {
        let Ok(mut s) = st.lock() else { return };
        s.wanted = keys;
        s.thread
    };
    unsafe {
        let _ = PostThreadMessageW(thread, WM_REREGISTER, WPARAM(0), LPARAM(0));
    }
}

/// Registration problem for this id (shown in the tray tooltip and in settings).
pub fn error(id: i32) -> Option<String> {
    STATE.get()?.lock().ok()?.status.iter().find(|s| s.0 == id).and_then(|s| s.2.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts() {
        assert_eq!(parse("Ctrl+Alt+B"), Some((MOD_NOREPEAT | MOD_CONTROL | MOD_ALT, b'B' as u32)));
        assert_eq!(parse("Ctrl+Shift+Alt+K"), Some((MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT | MOD_ALT, b'K' as u32)));
        assert_eq!(parse("ctrl + shift + f5").map(|x| x.1), Some(VK_F5.0 as u32));
        assert!(parse("B").is_none());
        assert!(parse("F9").is_some());
        assert!(parse("Ctrl+Alt").is_none());
        assert!(parse("Ctrl+Mouse3").is_none(), "mouse shortcuts are not for a typing app");
    }

    #[test]
    fn capture_waits_for_main_key_on_both_modifier_sides() {
        use egui::{Event, Key, Modifiers};
        let event = |key, modifiers, repeat| Event::Key { key, physical_key: Some(key), pressed: true, repeat, modifiers };
        for key in [Key::ControlLeft, Key::ControlRight, Key::AltLeft, Key::AltRight, Key::ShiftLeft, Key::ShiftRight, Key::SuperLeft, Key::SuperRight] {
            assert_eq!(capture(&[event(key, Modifiers::CTRL, false)]), None);
        }
        let mods = Modifiers { ctrl: true, alt: true, ..Default::default() };
        assert_eq!(capture(&[event(Key::ControlLeft, Modifiers::CTRL, false), event(Key::AltLeft, mods, false), event(Key::B, mods, false)]), Some(Capture::Set("Ctrl+Alt+B".into())));
        assert_eq!(capture(&[event(Key::V, Modifiers { ctrl: true, shift: true, ..Default::default() }, false)]), Some(Capture::Set("Ctrl+Shift+V".into())));
        assert_eq!(capture(&[event(Key::B, mods, true)]), None);
        assert_eq!(capture(&[event(Key::B, Modifiers::NONE, false)]), None);
        assert_eq!(capture(&[event(Key::F9, Modifiers::NONE, false)]), Some(Capture::Set("F9".into())));
        assert_eq!(capture(&[event(Key::Delete, Modifiers::NONE, false)]), Some(Capture::Clear));
        assert_eq!(capture(&[event(Key::Escape, Modifiers::NONE, false)]), Some(Capture::Cancel));
    }

    #[test]
    fn clipboard_combinations_reach_recorder_without_clipboard_contents() {
        use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
        let mods = egui::Modifiers { ctrl: true, alt: true, command: true, ..Default::default() };
        for (letter, code) in [("v", KeyCode::KeyV), ("c", KeyCode::KeyC), ("x", KeyCode::KeyX)] {
            let key = Key::Character(letter.into());
            let physical = PhysicalKey::Code(code);
            let event = clipboard_recording_event(&key, physical, true, false, mods).unwrap();
            assert_eq!(capture(&[event]), Some(Capture::Set(format!("Ctrl+Alt+{}", letter.to_uppercase()))));
            assert!(clipboard_recording_event(&key, physical, false, false, mods).is_none());
            assert!(clipboard_recording_event(&key, physical, true, false, egui::Modifiers::NONE).is_none());
            assert_eq!(capture(&[clipboard_recording_event(&key, physical, true, true, mods).unwrap()]), None);
        }
        let insert = clipboard_recording_event(&Key::Named(NamedKey::Insert), PhysicalKey::Code(KeyCode::Insert), true, false, egui::Modifiers::SHIFT).unwrap();
        assert_eq!(capture(&[insert]), Some(Capture::Set("Shift+Insert".into())));
    }
}
