//! The spike's own target: a top-level window with a multi-line EDIT control, on its own thread
//! with a normal message loop (so `TranslateMessage` composes dead keys exactly as any Win32 app).

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const WM_ACTIVATE_LAYOUT: u32 = WM_APP + 10; // wParam = HKL (0 = report current); result = HKL now active
const WM_LOAD_LAYOUT: u32 = WM_APP + 11; // lParam = *const u16 KLID; result = HKL or 0
const WM_UNLOAD_LAYOUT: u32 = WM_APP + 12; // wParam = HKL
const WM_FOCUS_EDIT: u32 = WM_APP + 13;

static EDIT: AtomicIsize = AtomicIsize::new(0);

pub struct TestWin {
    pub hwnd: HWND,
    pub edit: HWND,
    pub tid: u32,
}

unsafe impl Send for TestWin {}
unsafe impl Sync for TestWin {}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            let e = HWND(EDIT.load(Ordering::Relaxed) as *mut _);
            if !e.is_invalid() {
                let w = (lp.0 & 0xFFFF) as i32;
                let h = ((lp.0 >> 16) & 0xFFFF) as i32;
                let _ = MoveWindow(e, 0, 0, w, h, true);
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            let e = HWND(EDIT.load(Ordering::Relaxed) as *mut _);
            let _ = SetFocus(Some(e));
            LRESULT(0)
        }
        WM_FOCUS_EDIT => {
            let e = HWND(EDIT.load(Ordering::Relaxed) as *mut _);
            let _ = SetFocus(Some(e));
            LRESULT(0)
        }
        WM_ACTIVATE_LAYOUT => {
            if wp.0 != 0 {
                let _ = ActivateKeyboardLayout(HKL(wp.0 as *mut _), ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0));
            }
            LRESULT(GetKeyboardLayout(0).0 as isize)
        }
        WM_LOAD_LAYOUT => {
            // the KLID travels as a number so the message also works across processes
            let klid: Vec<u16> = format!("{:08X}", wp.0 as u32).encode_utf16().chain(Some(0)).collect();
            match LoadKeyboardLayoutW(PCWSTR(klid.as_ptr()), ACTIVATE_KEYBOARD_LAYOUT_FLAGS(KLF_ACTIVATE.0 | KLF_NOTELLSHELL.0)) {
                Ok(h) => LRESULT(h.0 as isize),
                Err(_) => LRESULT(0),
            }
        }
        WM_UNLOAD_LAYOUT => {
            let ok = UnloadKeyboardLayout(HKL(wp.0 as *mut _)).is_ok();
            LRESULT(ok as isize)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

impl TestWin {
    pub fn create(title: &str) -> TestWin {
        let (tx, rx) = mpsc::channel::<(isize, isize, u32)>();
        let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        std::thread::Builder::new()
            .name("test-window".into())
            .spawn(move || unsafe {
                let inst = GetModuleHandleW(None).unwrap();
                let class = w!("WinAutocorrectKeysSpike");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: HINSTANCE(inst.0),
                    lpszClassName: class,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut _),
                    ..Default::default()
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST,
                    class,
                    PCWSTR(title.as_ptr()),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    100,
                    100,
                    700,
                    320,
                    None,
                    None,
                    Some(HINSTANCE(inst.0)),
                    None,
                )
                .expect("window");
                let edit = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("EDIT"),
                    w!(""),
                    WS_CHILD | WS_VISIBLE | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_LEFT) as u32),
                    0,
                    0,
                    680,
                    280,
                    Some(hwnd),
                    None,
                    Some(HINSTANCE(inst.0)),
                    None,
                )
                .expect("edit");
                EDIT.store(edit.0 as isize, Ordering::Relaxed);
                let _ = SetFocus(Some(edit));
                let _ = tx.send((hwnd.0 as isize, edit.0 as isize, GetCurrentThreadId()));
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            })
            .expect("window thread");
        let (h, e, tid) = rx.recv().expect("window created");
        TestWin { hwnd: HWND(h as *mut _), edit: HWND(e as *mut _), tid }
    }

    /// Current layout of the window thread.
    pub fn layout(&self) -> isize {
        unsafe { SendMessageW(self.hwnd, WM_ACTIVATE_LAYOUT, Some(WPARAM(0)), Some(LPARAM(0))).0 }
    }

    /// Activate `hkl` on the window thread only. Returns the HKL now active.
    pub fn activate_layout(&self, hkl: isize) -> isize {
        unsafe { SendMessageW(self.hwnd, WM_ACTIVATE_LAYOUT, Some(WPARAM(hkl as usize)), Some(LPARAM(0))).0 }
    }

    /// Load (and activate on the window thread) a layout by KLID like "0000040C". 0 on failure.
    pub fn load_layout(&self, klid: &str) -> isize {
        let Ok(n) = u32::from_str_radix(klid, 16) else { return 0 };
        unsafe { SendMessageW(self.hwnd, WM_LOAD_LAYOUT, Some(WPARAM(n as usize)), Some(LPARAM(0))).0 }
    }

    /// A window served by another `keys.exe target` process.
    pub fn attach(hwnd: isize, edit: isize, tid: u32) -> TestWin {
        TestWin { hwnd: HWND(hwnd as *mut _), edit: HWND(edit as *mut _), tid }
    }

    /// `keys.exe target`: host the window in this process, print its handles, stay alive until
    /// stdin closes or the window is closed.
    pub fn serve() {
        let w = TestWin::create("WinAutocorrect keys spike: test target in a SEPARATE process (do not type here)");
        unsafe {
            let _ = SetForegroundWindow(w.hwnd);
        }
        println!("HWND {} EDIT {} TID {}", w.hwnd.0 as isize, w.edit.0 as isize, w.tid);
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        w.close();
        std::thread::sleep(std::time::Duration::from_millis(200));
    }

    pub fn unload_layout(&self, hkl: isize) -> bool {
        unsafe { SendMessageW(self.hwnd, WM_UNLOAD_LAYOUT, Some(WPARAM(hkl as usize)), Some(LPARAM(0))).0 != 0 }
    }

    pub fn clear(&self) {
        unsafe {
            let _ = SendMessageW(self.edit, WM_SETTEXT, Some(WPARAM(0)), Some(LPARAM(w!("").as_ptr() as isize)));
        }
    }

    pub fn text(&self) -> String {
        unsafe {
            let n = SendMessageW(self.edit, WM_GETTEXTLENGTH, Some(WPARAM(0)), Some(LPARAM(0))).0 as usize;
            let mut buf = vec![0u16; n + 1];
            let got = SendMessageW(self.edit, WM_GETTEXT, Some(WPARAM(buf.len())), Some(LPARAM(buf.as_mut_ptr() as isize))).0 as usize;
            String::from_utf16_lossy(&buf[..got.min(n)])
        }
    }

    pub fn is_foreground(&self) -> bool {
        unsafe { GetForegroundWindow() == self.hwnd }
    }

    /// Bring the window to the front and focus the EDIT. True if we are the foreground window.
    pub fn bring_to_front(&self) -> bool {
        unsafe {
            for attempt in 0..6 {
                if !self.is_foreground() {
                    let _ = ShowWindow(self.hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(self.hwnd);
                    std::thread::sleep(std::time::Duration::from_millis(60));
                }
                if !self.is_foreground() || attempt >= 2 {
                    // the classic: attach to the foreground thread's input (and the window's own
                    // thread, which may be another process), then ask again
                    let fg = GetForegroundWindow();
                    let fg_tid = GetWindowThreadProcessId(fg, None);
                    let own_tid = GetWindowThreadProcessId(self.hwnd, None);
                    let me = GetCurrentThreadId();
                    if fg_tid != 0 && fg_tid != me {
                        let _ = AttachThreadInput(me, fg_tid, true);
                    }
                    if own_tid != 0 && own_tid != me {
                        let _ = AttachThreadInput(me, own_tid, true);
                    }
                    let _ = SetForegroundWindow(self.hwnd);
                    let _ = BringWindowToTop(self.hwnd);
                    let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                    if fg_tid != 0 && fg_tid != me {
                        let _ = AttachThreadInput(me, fg_tid, false);
                    }
                    if own_tid != 0 && own_tid != me {
                        let _ = AttachThreadInput(me, own_tid, false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(60));
                }
                if !self.is_foreground() && attempt >= 4 {
                    // last resort: minimize/restore flips activation to us
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                    let _ = ShowWindow(self.hwnd, SW_RESTORE);
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
                let _ = SendMessageW(self.hwnd, WM_FOCUS_EDIT, Some(WPARAM(0)), Some(LPARAM(0)));
                // it must also stay in front: something else may grab activation back
                std::thread::sleep(std::time::Duration::from_millis(400));
                if self.is_foreground() {
                    return true;
                }
            }
            false
        }
    }

    pub fn close(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}
