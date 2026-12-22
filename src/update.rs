//! "Check for updates": the app's only internet request, made only when the button is pressed.
//! GitHub redirects `/releases/latest` to the newest release's page, so the version is read from
//! that address. Nothing is downloaded and nothing about the PC is sent.

use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::win::{self, wide};

const HOST: &str = "github.com";
const LATEST: &str = "/sravannotshravan/GameStatMonitor/releases/latest";
/// How long "Up to date" or "Check failed" stays on the button.
const SHOWN: Duration = Duration::from_secs(8);

type Version = [u32; 3];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum State {
    #[default]
    Idle,
    Checking,
    UpToDate(Instant),
    Failed(Instant),
    Newer(Version),
}

#[derive(Default)]
pub struct Updates(Arc<Mutex<State>>);

impl Updates {
    /// The button's text, and whether a newer version is waiting.
    pub fn label(&self) -> (String, bool) {
        match *self.0.lock().unwrap() {
            State::Checking => ("Checking…".into(), false),
            State::UpToDate(t) if t.elapsed() < SHOWN => ("Up to date".into(), false),
            State::Failed(t) if t.elapsed() < SHOWN => ("Couldn't check".into(), false),
            State::Newer([a, b, c]) => (format!("Get {a}.{b}.{c}"), true),
            _ => ("Check for updates".into(), false),
        }
    }

    /// Checks, or opens the download page once a newer version was found.
    pub fn press(&self) {
        let mut s = self.0.lock().unwrap();
        match *s {
            State::Checking => {}
            State::Newer(_) => open_page(),
            _ => {
                *s = State::Checking;
                let state = self.0.clone();
                std::thread::spawn(move || {
                    win::background_thread();
                    let found = latest_page().and_then(|url| version_of(&url));
                    *state.lock().unwrap() = outcome(found, parse(env!("CARGO_PKG_VERSION")));
                });
            }
        }
    }
}

fn outcome(latest: Option<Version>, mine: Option<Version>) -> State {
    match (latest, mine) {
        (Some(l), Some(m)) if l > m => State::Newer(l),
        (Some(_), Some(_)) => State::UpToDate(Instant::now()),
        _ => State::Failed(Instant::now()),
    }
}

fn parse(s: &str) -> Option<Version> {
    let v: Vec<u32> = s.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    v.try_into().ok()
}

/// The version in a release page's address, `…/releases/tag/v1.2.3`.
fn version_of(url: &str) -> Option<Version> {
    parse(url.trim().rsplit_once("/releases/tag/v")?.1)
}

/// Opens the fixed download page, never an address taken from the reply.
fn open_page() {
    let url = wide(&format!("https://{HOST}{LATEST}"));
    unsafe {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), url.as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

struct Handle(*mut std::ffi::c_void);
impl Handle {
    fn new(h: *mut std::ffi::c_void) -> Option<Handle> {
        (!h.is_null()).then_some(Handle(h))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

/// Where GitHub's "latest release" address points. HTTPS, headers only, redirect not followed.
fn latest_page() -> Option<String> {
    unsafe {
        let session = Handle::new(WinHttpOpen(wide("GameStatMonitor").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, 8000, 8000, 8000, 8000);
        let conn = Handle::new(WinHttpConnect(session.0, wide(HOST).as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let req = Handle::new(WinHttpOpenRequest(conn.0, wide("HEAD").as_ptr(), wide(LATEST).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE))?;
        let off = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
        if WinHttpSetOption(req.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const off).cast(), 4) == 0
            || WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(req.0, null_mut()) == 0
        {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut bytes = size_of_val(&buf) as u32;
        if WinHttpQueryHeaders(req.0, WINHTTP_QUERY_LOCATION, null(), buf.as_mut_ptr().cast(), &mut bytes, null_mut()) == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..bytes as usize / 2]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_version_from_the_release_page() {
        assert_eq!(version_of("https://github.com/a/b/releases/tag/v0.1.12"), Some([0, 1, 12]));
        // No releases yet, or something unexpected.
        for bad in ["https://github.com/a/b/releases", "https://github.com/a/b/releases/tag/v1.2", "https://github.com/a/b/releases/tag/v1.2.x", ""] {
            assert_eq!(version_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_newer_version_is_offered() {
        let is = |l, m| outcome(Some(l), Some(m));
        assert_eq!(is([0, 1, 10], [0, 1, 9]), State::Newer([0, 1, 10]));
        assert!(matches!(is([0, 1, 2], [0, 1, 2]), State::UpToDate(_)));
        assert!(matches!(is([0, 1, 2], [0, 2, 0]), State::UpToDate(_)));
        assert!(matches!(outcome(None, Some([0, 1, 2])), State::Failed(_)));
        assert!(parse(env!("CARGO_PKG_VERSION")).is_some());
    }
}
