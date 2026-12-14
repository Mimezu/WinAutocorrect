//! Updates, on a worker thread: a minute after start and every 6 hours, read the project's
//! latest GitHub release. A newer version's `WinAutocorrect.exe` is downloaded beside the
//! running one (`.new`), checked against the SHA-256 GitHub publishes for it, and swapped in
//! once the user has been away from the keyboard for 2 minutes with no game in front: the
//! running exe is renamed `.old` (Windows allows that), the new one takes its name, it starts
//! with `--after-update <pid>` (it waits for this process to end) and this one quits. Changed
//! dictionaries or a changed sentence model are staged into `.next` folders first (their files
//! are in use) and moved in at the next start (`download::apply_staged`). With no newer exe,
//! the app restarts itself the same way (same exe, once the user is away) so a data-only
//! release is in use within hours, not at the next reboot.
//! Off with `auto_update`; never in a dev build (an exe still in this repo's `target`) unless
//! `WINAUTOCORRECT_UPDATE_API` points at a test release. The tray's "Check for updates" does
//! the same at once, without waiting for the user to be away.
//! Pure parts (tested): the version compare, the release pick. Doc: docs/APP.md §5.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;

use crate::core::Shared;
use crate::sys::{download, http};
use crate::{data, log};

const API: &str = "https://api.github.com/repos/Mimezu/WinAutocorrect/releases/latest";
const FIRST_AFTER: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// Away from the keyboard this long before the app restarts itself.
const IDLE_BEFORE_RESTART: Duration = Duration::from_secs(120);
const EXE_ASSET: &str = "WinAutocorrect.exe";
/// Written before the restart, read (and removed) by the new version: "old version".
const MARKER: &str = "updated-from.txt";
/// Written before a restart for new data alone, read (and removed) at the next start.
const DATA_MARKER: &str = "data-updated.txt";

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

static RUNNING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
    pub browser_download_url: String,
}

/// `v1.2.3` or `1.2.3` -> (1, 2, 3).
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("").parse::<u32>());
    let a = it.next()?.ok()?;
    let b = it.next().unwrap_or(Ok(0)).ok()?;
    let c = it.next().unwrap_or(Ok(0)).ok()?;
    Some((a, b, c))
}

/// The release's exe and its SHA-256, when it is a newer published version than `current`.
pub fn pick(rel: &Release, current: &str) -> Option<(Asset, String)> {
    if rel.draft || rel.prerelease || parse_version(&rel.tag_name)? <= parse_version(current)? {
        return None;
    }
    let a = rel.assets.iter().find(|a| a.name.eq_ignore_ascii_case(EXE_ASSET))?;
    let sha = a.digest.as_deref()?.strip_prefix("sha256:")?.to_ascii_lowercase();
    (sha.len() == 64).then(|| (a.clone(), sha))
}

fn api_url() -> String {
    std::env::var("WINAUTOCORRECT_UPDATE_API").unwrap_or_else(|_| API.to_string())
}

/// Updates are possible here: a published exe (or a test release named by the environment).
pub fn possible() -> bool {
    crate::app::dev_repo().is_none() || std::env::var_os("WINAUTOCORRECT_UPDATE_API").is_some()
}

/// The background checks (call once at start).
pub fn start(shared: Arc<Shared>) {
    if !possible() {
        return;
    }
    std::thread::Builder::new()
        .name("update".into())
        .spawn(move || {
            std::thread::sleep(FIRST_AFTER);
            remove_old();
            loop {
                if shared.settings.lock().map(|s| s.auto_update).unwrap_or(false) {
                    run(&shared, false);
                }
                std::thread::sleep(EVERY);
            }
        })
        .ok();
}

/// The tray's "Check for updates": now, and a newer version restarts at once.
pub fn check_now(shared: Arc<Shared>) {
    if !possible() {
        shared.toast("Updates", "This copy runs from its build folder: it does not update itself.");
        return;
    }
    std::thread::Builder::new().name("update-now".into()).spawn(move || run(&shared, true)).ok();
}

fn run(shared: &Arc<Shared>, now: bool) {
    if RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let r = check(shared, now);
    RUNNING.store(false, Ordering::Release);
    match r {
        Ok(Some(v)) => log!("update: {VERSION} -> {v}, restarting"),
        Ok(None) => {
            if now {
                shared.toast("WinAutocorrect is up to date", &format!("Version {VERSION} is the latest."));
            }
        }
        Err(e) => {
            log!("update: {e}");
            if now {
                shared.toast("Update check failed", &e);
            }
        }
    }
}

/// Look, stage, swap and restart. Some(version) when the restart is under way.
fn check(shared: &Arc<Shared>, now: bool) -> Result<Option<String>, String> {
    let r = http::get(&api_url(), &[("Accept", "application/vnd.github+json")], 30_000)?;
    if !r.ok() {
        return Err(format!("release: {}", r.error()));
    }
    let rel: Release = serde_json::from_slice(&r.body).map_err(|e| format!("release: {e}"))?;
    // the data and the model first: the next start (this update's, or any) moves them in
    let base = shared.settings.lock().map(|s| s.effective_data_url()).unwrap_or_else(|_| crate::settings::DEFAULT_DATA_URL.to_string());
    let mut staged = Vec::new();
    for (name, dir, what) in [(data::MANIFEST_NAME, download::target_dir(), "dictionaries"), (data::SENTENCE_MANIFEST_NAME, download::model_dir(), "sentence model")] {
        match download::stage(shared, &base, name, &dir) {
            Ok(true) => log!("update: {name} staged for the next start"),
            Ok(false) => {}
            Err(e) => log!("update: {name}: {e}"),
        }
        if download::staged(&dir, name) {
            staged.push(what);
        }
    }
    let Some((asset, sha)) = pick(&rel, VERSION) else {
        if staged.is_empty() {
            return Ok(None);
        }
        // new data alone: restart this same exe to move it in
        if !now {
            wait_until_away(shared);
            if !shared.settings.lock().map(|s| s.auto_update).unwrap_or(false) {
                return Ok(None);
            }
        }
        let exe = std::env::current_exe().map_err(|e| format!("exe path: {e}"))?;
        let what = staged.join(" and ");
        let _ = crate::settings::atomic_write(&crate::settings::data_dir().join(DATA_MARKER), what.as_bytes());
        if let Err(e) = restart(shared, &exe) {
            let _ = std::fs::remove_file(crate::settings::data_dir().join(DATA_MARKER));
            return Err(format!("cannot restart for the new {what}: {e}"));
        }
        return Ok(Some(format!("new {what}")));
    };
    let exe = std::env::current_exe().map_err(|e| format!("exe path: {e}"))?;
    let new = with_suffix(&exe, ".new");
    fetch_exe(&asset, &sha, &new)?;
    log!("update: {} downloaded and verified", rel.tag_name);
    if !now {
        wait_until_away(shared);
        if !shared.settings.lock().map(|s| s.auto_update).unwrap_or(false) {
            return Ok(None);
        }
    }
    swap_and_restart(shared, &exe, &new, &rel.tag_name)?;
    Ok(Some(rel.tag_name))
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn fetch_exe(asset: &Asset, sha: &str, dst: &Path) -> Result<(), String> {
    if std::fs::metadata(dst).map(|m| m.len()).ok() == Some(asset.size) && data::sha256_file(dst).ok().as_deref() == Some(sha) {
        return Ok(());
    }
    let part = with_suffix(dst, ".part");
    let _ = std::fs::remove_file(&part);
    let len = http::get_to_file(&asset.browser_download_url, &part, 0, 60_000, &mut |_, _| {})?;
    let ok = len == asset.size && data::sha256_file(&part).ok().as_deref() == Some(sha);
    if !ok {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{}: size or SHA-256 differs from the release, not installed", asset.name));
    }
    let _ = std::fs::remove_file(dst);
    std::fs::rename(&part, dst).map_err(|e| format!("{}: {e}", dst.display()))
}

/// Until nothing was typed or clicked for 2 minutes, with no game in front.
fn wait_until_away(shared: &Shared) {
    loop {
        let game = shared.snapshot.lock().map(|s| s.kind == crate::apps::RuleKind::Game).unwrap_or(false);
        if idle() >= IDLE_BEFORE_RESTART && !game {
            return;
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}

fn idle() -> Duration {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if unsafe { GetLastInputInfo(&mut li) }.as_bool() {
        Duration::from_millis(unsafe { GetTickCount() }.wrapping_sub(li.dwTime) as u64)
    } else {
        Duration::ZERO
    }
}

fn swap_and_restart(shared: &Shared, exe: &Path, new: &Path, tag: &str) -> Result<(), String> {
    let old = with_suffix(exe, ".old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| format!("cannot move {} aside: {e}", exe.display()))?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(format!("cannot put the new version in place: {e}"));
    }
    let _ = crate::settings::atomic_write(&crate::settings::data_dir().join(MARKER), VERSION.as_bytes());
    if let Err(e) = restart(shared, exe) {
        // (the old one goes back: nothing changed for the user)
        let _ = std::fs::rename(exe, new);
        let _ = std::fs::rename(&old, exe);
        let _ = std::fs::remove_file(crate::settings::data_dir().join(MARKER));
        return Err(format!("cannot start {tag}: {e}"));
    }
    Ok(())
}

/// Start `exe` (it waits for this process to end) and quit this one.
fn restart(shared: &Shared, exe: &Path) -> std::io::Result<()> {
    let pid = std::process::id().to_string();
    std::process::Command::new(exe).args(["--tray", "--after-update", &pid]).spawn()?;
    shared.refresh_tray();
    crate::sys::single::quit_running();
    Ok(())
}

/// The previous version's exe, kept until the new one ran (removed at the first check).
fn remove_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(with_suffix(&exe, ".old"));
        let _ = std::fs::remove_file(with_suffix(&exe, ".new.part"));
    }
}

/// `--after-update <pid>`: wait (up to 15 s) for the previous version to quit, so this one can
/// take the single-instance lock.
pub fn wait_for(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, 15_000);
            let _ = CloseHandle(h);
        }
    }
}

/// What a restart for new data alone brought in ("dictionaries", ...), once (the marker is removed).
pub fn data_updated() -> Option<String> {
    let p = crate::settings::data_dir().join(DATA_MARKER);
    let v = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    Some(v.trim().to_string())
}

/// The version this one replaced, once (the marker is removed).
pub fn updated_from() -> Option<String> {
    let p = crate::settings::data_dir().join(MARKER);
    let v = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    Some(v.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str, digest: Option<&str>) -> Release {
        Release { tag_name: tag.into(), draft: false, prerelease: false, assets: vec![Asset { name: "WinAutocorrect.exe".into(), size: 10, digest: digest.map(String::from), browser_download_url: "https://x/WinAutocorrect.exe".into() }] }
    }

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(parse_version("v0.10.2"), Some((0, 10, 2)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("data"), None);
        assert!(parse_version("v0.10.0") > parse_version("0.9.9"));
    }

    #[test]
    fn only_a_newer_published_exe_with_its_sha256_is_taken() {
        let sha = "ab".repeat(32);
        let d = format!("sha256:{sha}");
        assert_eq!(pick(&rel("v0.3.0", Some(&d)), "0.2.0").map(|p| p.1), Some(sha.clone()));
        assert!(pick(&rel("v0.2.0", Some(&d)), "0.2.0").is_none(), "same version");
        assert!(pick(&rel("v0.1.9", Some(&d)), "0.2.0").is_none(), "older");
        assert!(pick(&rel("v0.3.0", None), "0.2.0").is_none(), "no digest: nothing to check it against");
        assert!(pick(&rel("data", Some(&d)), "0.2.0").is_none());
        let mut pre = rel("v0.3.0", Some(&d));
        pre.prerelease = true;
        assert!(pick(&pre, "0.2.0").is_none());
    }
}
