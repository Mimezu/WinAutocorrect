//! Start with Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\WinAutocorrect =
//! "<exe>" --tray`, rewritten at each start while the switch is on (the exe may move). A Run
//! key beats a Startup-folder shortcut: no COM, trivially reversible (05 §2.2).

use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, w};

const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("WinAutocorrect");

/// The command the Run key should hold for this exe.
pub fn command(exe: &std::path::Path) -> String {
    format!("\"{}\" --tray", exe.display())
}

fn open(write: bool) -> Option<HKEY> {
    let mut h = HKEY::default();
    let sam = if write { KEY_SET_VALUE | KEY_QUERY_VALUE } else { KEY_QUERY_VALUE };
    unsafe {
        if write {
            RegCreateKeyExW(HKEY_CURRENT_USER, KEY, None, None, REG_OPTION_NON_VOLATILE, sam, None, &mut h, None).is_ok().then_some(h)
        } else {
            RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, sam, &mut h).is_ok().then_some(h)
        }
    }
}

/// What the Run key holds now, if anything.
pub fn current() -> Option<String> {
    let h = open(false)?;
    let mut ty = REG_VALUE_TYPE::default();
    let mut buf = vec![0u8; 2048];
    let mut len = buf.len() as u32;
    let r = unsafe { RegQueryValueExW(h, NAME, None, Some(&mut ty), Some(buf.as_mut_ptr()), Some(&mut len)) };
    unsafe {
        let _ = RegCloseKey(h);
    }
    if !r.is_ok() || ty != REG_SZ {
        return None;
    }
    let units: Vec<u16> = buf[..len as usize].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..end]))
}

/// Write or remove the value. Returns the error in words.
pub fn set(on: bool, exe: &std::path::Path) -> Result<(), String> {
    let h = open(true).ok_or("could not open the Run key")?;
    let r = unsafe {
        if on {
            let bytes: Vec<u8> = command(exe).encode_utf16().chain(std::iter::once(0u16)).flat_map(|u| u.to_le_bytes()).collect();
            RegSetValueExW(h, NAME, None, REG_SZ, Some(&bytes))
        } else {
            let r = RegDeleteValueW(h, NAME);
            if r == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND { windows::Win32::Foundation::ERROR_SUCCESS } else { r }
        }
    };
    unsafe {
        let _ = RegCloseKey(h);
    }
    if r.is_ok() { Ok(()) } else { Err(format!("registry error {}", r.0)) }
}

/// Keep the key in step with the setting (called at each start).
pub fn sync(on: bool) -> Result<(), String> {
    // (a test copy with its own data folder must not take the installed app's place)
    if std::env::var_os("WINAUTOCORRECT_DATA").is_some() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let want = on.then(|| command(&exe));
    if current() == want {
        return Ok(());
    }
    set(on, &exe)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_command_quotes_the_path_and_starts_hidden() {
        assert_eq!(super::command(std::path::Path::new(r"C:\Apps\WinAutocorrect.exe")), r#""C:\Apps\WinAutocorrect.exe" --tray"#);
    }

    /// Reads the Run key only (no write: the user's registry is not a test fixture).
    #[test]
    fn reading_the_run_key_does_not_fail() {
        let _ = super::current();
    }
}
