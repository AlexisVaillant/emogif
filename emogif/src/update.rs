//! "Check for updates", in the icon menu: asks GitHub for the latest release
//! of Emogif and compares it with this version. Only when the user clicks:
//! Emogif never connects on its own. Nothing is downloaded or installed: the
//! release page opens in the browser.

use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};

use serde::Deserialize;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Networking::WinHttp::{
            INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD,
            WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders,
            WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
            WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
        },
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                IDYES, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
                PostMessageW, SW_SHOWNORMAL,
            },
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::lang::tr;

/// "https://github.com/<owner>/<repo>", from Cargo.toml.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// A release is a few kilobytes of JSON: anything much larger is refused.
const MAX_ANSWER: usize = 1 << 20;
/// For each step of the request (name resolution, connection, sending,
/// receiving).
const TIMEOUT_MS: i32 = 10_000;

#[derive(Debug, PartialEq)]
pub enum Check {
    UpToDate,
    /// Tag of the newer release, such as "v0.2.0".
    Available(String),
}

/// Answer of the check running in the background.
static RESULT: Mutex<Option<Result<Check, String>>> = Mutex::new(None);
static CHECKING: AtomicBool = AtomicBool::new(false);

/// Checks in the background, then posts `msg` to `hwnd`, whose handler calls
/// `show_result`. Ignored while a check is already running.
pub fn check_in_background(hwnd: HWND, msg: u32) {
    if CHECKING.swap(true, SeqCst) {
        return;
    }
    let hwnd = hwnd.0 as isize;
    let spawned = std::thread::Builder::new().name("emogif-update".into()).spawn(move || {
        let result = check();
        match &result {
            Ok(c) => log::info!("Update check: {c:?} (this is v{VERSION})"),
            Err(e) => log::warn!("Update check failed: {e}"),
        }
        *RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    });
    if let Err(e) = spawned {
        log::error!("Update check not started: {e}");
        CHECKING.store(false, SeqCst);
    }
}

/// Shows the answer of the last check in a dialog box, and opens the
/// download page if asked. Modal: call it without borrowing the application
/// state.
pub fn show_result(owner: HWND) {
    let Some(result) = RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    CHECKING.store(false, SeqCst);
    let (text, style) = match &result {
        Ok(Check::Available(tag)) => (
            tr(
                format!("Emogif {tag} is available (you have v{VERSION}).\n\nOpen the download page?"),
                format!("Emogif {tag} est disponible (tu as la v{VERSION}).\n\nOuvrir la page de téléchargement ?"),
            ),
            MB_YESNO | MB_ICONINFORMATION,
        ),
        Ok(Check::UpToDate) => (
            tr(
                format!("Emogif v{VERSION} is up to date."),
                format!("Emogif v{VERSION} est à jour."),
            ),
            MB_OK | MB_ICONINFORMATION,
        ),
        Err(e) => (
            tr(
                format!("Could not check for updates: {e}"),
                format!("Impossible de vérifier les mises à jour : {e}"),
            ),
            MB_OK | MB_ICONWARNING,
        ),
    };
    let answer = unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(text),
            w!("Emogif"),
            style | MB_SETFOREGROUND,
        )
    };
    if matches!(result, Ok(Check::Available(_))) && answer == IDYES {
        let page = HSTRING::from(format!("{}/releases/latest", REPOSITORY.trim_end_matches('/')));
        unsafe {
            ShellExecuteW(None, w!("open"), &page, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        }
    }
}

/// Asks GitHub for the latest release (network: not on the UI thread).
pub fn check() -> Result<Check, String> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
    }

    let path = api_path(REPOSITORY).ok_or("no GitHub repository in Cargo.toml")?;
    let answer = http_get("api.github.com", &path)?;
    let tag = serde_json::from_slice::<Release>(&answer)
        .map_err(|e| format!("unexpected answer from GitHub ({e})"))?
        .tag_name;
    let (Some(latest), Some(current)) = (version(&tag), version(VERSION)) else {
        return Err(format!("unexpected version number: {tag}"));
    };
    Ok(if latest > current {
        Check::Available(tag)
    } else {
        Check::UpToDate
    })
}

/// "https://github.com/owner/repo" → "/repos/owner/repo/releases/latest".
fn api_path(repository: &str) -> Option<String> {
    let repo = repository
        .strip_prefix("https://github.com/")?
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let mut parts = repo.split('/');
    let valid = |p: Option<&str>| {
        p.is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
    };
    (valid(parts.next()) && valid(parts.next()) && parts.next().is_none())
        .then(|| format!("/repos/{repo}/releases/latest"))
}

/// "v1.2.3", "1.2.3" or "1.2.3-beta" → (1, 2, 3).
fn version(text: &str) -> Option<(u64, u64, u64)> {
    let core = text.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) => Some((major, minor, patch)),
        _ => None,
    }
}

/// WinHTTP handle, closed when dropped.
struct Internet(*mut c_void);

impl Internet {
    fn new(handle: *mut c_void) -> Result<Self, String> {
        if handle.is_null() {
            Err(unreachable_github(windows::core::Error::from_win32()))
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Internet {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn unreachable_github(e: windows::core::Error) -> String {
    tr(
        format!("could not reach GitHub ({})", e.code()),
        format!("impossible de joindre GitHub ({})", e.code()),
    )
}

/// HTTPS GET; the body of a 200 answer.
fn http_get(host: &str, path: &str) -> Result<Vec<u8>, String> {
    unsafe {
        let agent = HSTRING::from(format!("Emogif/{VERSION}"));
        let session = Internet::new(WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS).map_err(unreachable_github)?;
        let connect = Internet::new(WinHttpConnect(
            session.0,
            &HSTRING::from(host),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Internet::new(WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28"
            .encode_utf16()
            .collect();
        WinHttpAddRequestHeaders(request.0, &headers, WINHTTP_ADDREQ_FLAG_ADD).map_err(unreachable_github)?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(unreachable_github)?;
        WinHttpReceiveResponse(request.0, null_mut()).map_err(unreachable_github)?;

        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            null_mut(),
        )
        .map_err(unreachable_github)?;
        match status {
            200 => {}
            404 => return Err(tr("no release published yet", "aucune version publiée pour l'instant").into()),
            _ => return Err(format!("GitHub: HTTP {status}")),
        }

        let mut answer = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read)
                .map_err(unreachable_github)?;
            if read == 0 {
                return Ok(answer);
            }
            answer.extend_from_slice(&buf[..read as usize]);
            if answer.len() > MAX_ANSWER {
                return Err("GitHub: answer too large".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_version_numbers() {
        assert_eq!(version("v0.2.10"), Some((0, 2, 10)));
        assert_eq!(version("1.0.0-beta.1"), Some((1, 0, 0)));
        assert_eq!(version(" 3.4.5+build "), Some((3, 4, 5)));
        assert_eq!(version("v1.2"), None);
        assert_eq!(version("v1.2.3.4"), None);
        assert_eq!(version("latest"), None);
        // Numeric order, not text order.
        assert!(version("v0.10.0") > version("v0.9.9"));
        assert!(version(VERSION).is_some());
    }

    #[test]
    fn builds_the_api_path_from_the_repository() {
        assert_eq!(
            api_path("https://github.com/AlexisVaillant/emogif").as_deref(),
            Some("/repos/AlexisVaillant/emogif/releases/latest")
        );
        assert_eq!(
            api_path("https://github.com/a/b.git/").as_deref(),
            Some("/repos/a/b/releases/latest")
        );
        assert_eq!(api_path(""), None);
        assert_eq!(api_path("https://gitlab.com/a/b"), None);
        assert_eq!(api_path("https://github.com/a"), None);
        assert_eq!(api_path("https://github.com/a/b/c"), None);
        assert_eq!(api_path("https://github.com/a/b?x=1"), None);
        assert!(api_path(REPOSITORY).is_some());
    }

    #[test]
    #[ignore = "asks GitHub"]
    fn asks_github() {
        let result = check();
        assert!(result.is_ok(), "{result:?}");
    }
}
