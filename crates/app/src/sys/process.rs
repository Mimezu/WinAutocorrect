//! Who is in front: the process behind a window (exe name and path), its product name from
//! the version resource (Battle.net renames its exe while it updates, SPEC §9), the window
//! class and title, and whether the process is elevated (our hook cannot inject there).
//! From spikes/context/src/sys.rs plus the version-resource and elevation reads.
//! Rule: the title is read for the per-app rules only and never logged.

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowTextW, GetWindowThreadProcessId};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// The full image path of a process; `None` when it cannot be opened (elevated, protected).
pub fn image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The file name of a path.
pub fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

/// (pid, thread id) of a window.
pub fn window_pid_tid(hwnd: HWND) -> (u32, u32) {
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid, tid)
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// `ProductName` from the exe's version resource, in its first language.
pub fn product_name(path: &str) -> Option<String> {
    unsafe {
        let wide = HSTRING::from(path);
        let size = GetFileVersionInfoSizeW(&wide, None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(&wide, Some(0), size, block.as_mut_ptr().cast()).ok()?;
        // the languages the resource holds
        let mut p: *mut core::ffi::c_void = core::ptr::null_mut();
        let mut n = 0u32;
        if !VerQueryValueW(block.as_ptr().cast(), PCWSTR(HSTRING::from("\\VarFileInfo\\Translation").as_ptr()), &mut p, &mut n).as_bool() || p.is_null() || n < 4 {
            return None;
        }
        let pairs = std::slice::from_raw_parts(p as *const u16, (n / 2) as usize);
        for pair in pairs.as_chunks::<2>().0 {
            let sub = format!("\\StringFileInfo\\{:04x}{:04x}\\ProductName", pair[0], pair[1]);
            let mut q: *mut core::ffi::c_void = core::ptr::null_mut();
            let mut m = 0u32;
            if VerQueryValueW(block.as_ptr().cast(), PCWSTR(HSTRING::from(sub).as_ptr()), &mut q, &mut m).as_bool() && !q.is_null() && m > 1 {
                let s = std::slice::from_raw_parts(q as *const u16, m as usize);
                let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                let name = String::from_utf16_lossy(&s[..end]).trim().to_string();
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
        None
    }
}

/// Is the process elevated? `None` when its token cannot be read (treated as elevated).
pub fn is_elevated(pid: u32) -> Option<bool> {
    unsafe {
        let h = if pid == std::process::id() { GetCurrentProcess() } else { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
        let r = token_elevated(h);
        if pid != std::process::id() {
            let _ = CloseHandle(h);
        }
        r
    }
}

unsafe fn token_elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut tok).ok()?;
        let mut el = TOKEN_ELEVATION::default();
        let mut n = 0u32;
        let r = GetTokenInformation(tok, TokenElevation, Some((&mut el as *mut TOKEN_ELEVATION).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n);
        let _ = CloseHandle(tok);
        r.ok()?;
        Some(el.TokenIsElevated != 0)
    }
}

/// An app with a window on screen (the Apps page's "add from the running apps").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningApp {
    /// The specific product name, if the exe has one (`apps::specific_product`).
    pub product: String,
    pub exe: String,
    pub pid: u32,
}

/// Every visible, titled, unowned top-level window's process, once per exe, sorted by name.
/// Our own process is left out. Titles are read for nothing (never logged, never shown).
pub fn running_apps() -> Vec<RunningApp> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GW_OWNER, GetWindow, GetWindowTextLengthW, IsWindowVisible};
    use windows::core::BOOL;
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let out = &mut *(lp.0 as *mut Vec<u32>);
            if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 && GetWindow(hwnd, GW_OWNER).is_err() {
                let (pid, _) = window_pid_tid(hwnd);
                if pid != 0 && !out.contains(&pid) {
                    out.push(pid);
                }
            }
            BOOL(1)
        }
    }
    let mut pids: Vec<u32> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut pids as *mut Vec<u32> as isize));
    }
    let mut apps: Vec<RunningApp> = vec![];
    for pid in pids {
        if pid == std::process::id() {
            continue;
        }
        let Some(path) = image_path(pid) else { continue };
        let exe = file_name(&path);
        if exe.is_empty() || apps.iter().any(|a| a.exe.eq_ignore_ascii_case(&exe)) {
            continue;
        }
        let product = product_name(&path).map(|p| crate::apps::specific_product(&p).to_string()).unwrap_or_default();
        apps.push(RunningApp { product, exe, pid });
    }
    apps.sort_by_key(|a| a.label().to_lowercase());
    apps
}

impl RunningApp {
    /// What the list shows: the product name, else the exe.
    pub fn label(&self) -> &str {
        if self.product.is_empty() { &self.exe } else { &self.product }
    }

    /// The rule that targets this app (the product name when it is specific, else the exe).
    pub fn rule(&self, mode: crate::apps::Mode) -> crate::apps::Rule {
        use crate::apps::{Rule, RuleKind};
        if self.product.is_empty() { Rule::exe(&self.exe, mode, RuleKind::User) } else { Rule::product(&self.product, mode, RuleKind::User) }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_running_app_is_keyed_like_the_context_thread_keys_it() {
        use super::RunningApp;
        use crate::apps::Mode;
        let np = RunningApp { product: String::new(), exe: "notepad.exe".into(), pid: 1 };
        assert_eq!(np.label(), "notepad.exe");
        assert_eq!(np.rule(Mode::Off).exe.as_deref(), Some("notepad.exe"));
        let d = RunningApp { product: "Discord".into(), exe: "Discord.exe".into(), pid: 2 };
        assert_eq!(d.label(), "Discord");
        assert_eq!(d.rule(Mode::Correct).product.as_deref(), Some("Discord"));
    }

    /// Enumerates windows without touching any (read-only Win32 calls).
    #[test]
    fn listing_the_running_apps_does_not_fail() {
        let apps = super::running_apps();
        assert!(apps.iter().all(|a| a.pid != std::process::id()));
    }

    #[test]
    fn our_own_process_answers() {
        let me = std::process::id();
        let path = super::image_path(me).expect("our own image path");
        assert!(super::file_name(&path).to_ascii_lowercase().ends_with(".exe"));
        assert!(super::is_elevated(me).is_some());
        // (a test binary has no version resource; a system exe has)
        let notepad = r"C:\Windows\System32\notepad.exe";
        if std::path::Path::new(notepad).exists() {
            assert!(super::product_name(notepad).is_some_and(|p| !p.is_empty()));
        }
    }
}
