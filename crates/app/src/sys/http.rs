//! Minimal HTTP(S) client on WinHTTP (Mosaic's `sys/http.rs`: built into Windows, TLS and
//! the system proxy for free). Blocking: always call from a worker thread. Adds a streaming
//! GET into a file with a `Range` header (resume) and progress, for the data download.
//! Redirects: WinHTTP follows https→https itself (GitHub release assets redirect to
//! objects.githubusercontent.com); a 3xx that still comes back is followed once more by hand.

use std::io::Write;

use windows::Win32::Networking::WinHttp::*;
use windows::core::PCWSTR;

pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn error(&self) -> String {
        let t: String = self.text().chars().take(120).collect();
        format!("HTTP {}: {}", self.status, t.trim())
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct H(*mut core::ffi::c_void);
impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn last_err(what: &str) -> String {
    let e = windows::core::Error::from_thread();
    let code = e.code().0 as u32 & 0xffff;
    let hint = match code {
        12002 => "timed out",
        12007 => "server name not resolved (no internet?)",
        12029 => "could not connect",
        12030 => "connection closed",
        12175 | 12045 | 12169 => "TLS / certificate problem",
        _ => "",
    };
    if hint.is_empty() { format!("{what} failed (WinHTTP {code})") } else { format!("{what}: {hint}") }
}

/// An open request with its response headers read.
struct Open {
    _session: H,
    _conn: H,
    req: H,
    status: u32,
}

fn open(method: &str, url: &str, headers: &[(&str, &str)], timeout_ms: u32) -> Result<Open, String> {
    let url_w = wide(url);
    unsafe {
        let mut uc = URL_COMPONENTS { dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32, dwSchemeLength: u32::MAX, dwHostNameLength: u32::MAX, dwUrlPathLength: u32::MAX, dwExtraInfoLength: u32::MAX, ..Default::default() };
        WinHttpCrackUrl(&url_w[..url_w.len() - 1], 0, &mut uc).map_err(|_| format!("bad URL: {url}"))?;
        // SAFETY: crack succeeded, so each non-null pointer/length pair points into `url_w`,
        // alive to the end of the fn; a missing component is null (or length 0).
        let part = |p: *mut u16, n: u32| if p.is_null() || n == 0 { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize)) };
        let host = part(uc.lpszHostName.0, uc.dwHostNameLength);
        let mut path = part(uc.lpszUrlPath.0, uc.dwUrlPathLength);
        path.push_str(&part(uc.lpszExtraInfo.0, uc.dwExtraInfoLength));
        if path.is_empty() {
            path.push('/');
        }
        let secure = uc.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
        let agent = wide(concat!("WinAutocorrect/", env!("CARGO_PKG_VERSION")));
        let session = H(WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(last_err("WinHttpOpen"));
        }
        let t = timeout_ms as i32;
        let _ = WinHttpSetTimeouts(session.0, t, t, t, t);
        let host_w = wide(&host);
        let conn = H(WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), uc.nPort, 0));
        if conn.0.is_null() {
            return Err(last_err("connect"));
        }
        let method_w = wide(method);
        let path_w = wide(&path);
        let req = H(WinHttpOpenRequest(conn.0, PCWSTR(method_w.as_ptr()), PCWSTR(path_w.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) }));
        if req.0.is_null() {
            return Err(last_err("request"));
        }
        let hdr: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let hdr_w: Vec<u16> = hdr.encode_utf16().collect();
        WinHttpSendRequest(req.0, if hdr_w.is_empty() { None } else { Some(&hdr_w) }, None, 0, 0, 0).map_err(|_| last_err(&format!("{method} {host}")))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|_| last_err(&format!("{method} {host}")))?;
        let mut status = 0u32;
        let mut size = 4u32;
        let _ = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as _), &mut size, std::ptr::null_mut());
        Ok(Open { _session: session, _conn: conn, req, status })
    }
}

/// The `Location` header of a redirect, if any.
fn location(o: &Open) -> Option<String> {
    unsafe {
        let mut buf = [0u16; 2048];
        let mut size = (buf.len() * 2) as u32;
        let name = wide("Location");
        WinHttpQueryHeaders(o.req.0, WINHTTP_QUERY_CUSTOM, PCWSTR(name.as_ptr()), Some(buf.as_mut_ptr() as _), &mut size, std::ptr::null_mut()).ok()?;
        let n = (size as usize / 2).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]).trim().to_string()).filter(|s| !s.is_empty())
    }
}

/// Read the body in pieces; `sink` gets each piece.
fn read_body(o: &Open, sink: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let mut buf = vec![0u8; 1 << 16];
    unsafe {
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(o.req.0, &mut avail).is_err() {
                return Err(last_err("read"));
            }
            if avail == 0 {
                return Ok(());
            }
            let want = (avail as usize).min(buf.len());
            let mut got = 0u32;
            if WinHttpReadData(o.req.0, buf.as_mut_ptr() as _, want as u32, &mut got).is_err() {
                return Err(last_err("read"));
            }
            if got == 0 {
                return Ok(());
            }
            sink(&buf[..got as usize])?;
        }
    }
}

fn is_redirect(status: u32) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// GET into memory (manifests, small files), following up to 3 redirects.
pub fn get(url: &str, headers: &[(&str, &str)], timeout_ms: u32) -> Result<Response, String> {
    let mut url = url.to_string();
    for _ in 0..4 {
        let o = open("GET", &url, headers, timeout_ms)?;
        if is_redirect(o.status)
            && let Some(l) = location(&o)
        {
            url = l;
            continue;
        }
        let mut body = Vec::new();
        read_body(&o, &mut |b| {
            body.extend_from_slice(b);
            Ok(())
        })?;
        return Ok(Response { status: o.status, body });
    }
    Err("too many redirects".into())
}

/// GET into a file, appending from `offset` (a `Range` request; a server that answers 200
/// instead of 206 sends the whole file, which then starts over). `progress(done, total)` is
/// called as bytes land (`total` = 0 when unknown). Returns the file's final length.
pub fn get_to_file(url: &str, path: &std::path::Path, offset: u64, timeout_ms: u32, progress: &mut dyn FnMut(u64, u64)) -> Result<u64, String> {
    let mut url = url.to_string();
    let range = format!("bytes={offset}-");
    for _ in 0..4 {
        let headers: Vec<(&str, &str)> = if offset > 0 { vec![("Range", range.as_str())] } else { vec![] };
        let o = open("GET", &url, &headers, timeout_ms)?;
        if is_redirect(o.status)
            && let Some(l) = location(&o)
        {
            url = l;
            continue;
        }
        if !(200..300).contains(&o.status) {
            let mut body = Vec::new();
            let _ = read_body(&o, &mut |b| {
                if body.len() < 4096 {
                    body.extend_from_slice(b);
                }
                Ok(())
            });
            return Err(Response { status: o.status, body }.error());
        }
        let resume = o.status == 206 && offset > 0;
        let mut done = if resume { offset } else { 0 };
        let total = {
            let mut len = 0u32;
            let mut size = 4u32;
            unsafe {
                let _ = WinHttpQueryHeaders(o.req.0, WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut len as *mut u32 as _), &mut size, std::ptr::null_mut());
            }
            if len == 0 { 0 } else { done + len as u64 }
        };
        let mut f = std::fs::OpenOptions::new().create(true).append(resume).write(true).truncate(!resume).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut f_err: Option<String> = None;
        read_body(&o, &mut |b| {
            if let Err(e) = f.write_all(b) {
                f_err = Some(format!("{}: {e}", path.display()));
                return Err(f_err.clone().unwrap());
            }
            done += b.len() as u64;
            progress(done, total);
            Ok(())
        })?;
        f.flush().map_err(|e| e.to_string())?;
        let _ = f.sync_data();
        return Ok(done);
    }
    Err("too many redirects".into())
}
