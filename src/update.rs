//! Asks GitHub Releases for a newer version. It only reads the latest tag and, after the
//! user agrees, opens the release page in the browser. Nothing is downloaded or installed here.

use std::{ffi::c_void, ptr};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Networking::WinHttp::*,
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO,
                MessageBoxW, PostMessageW, SW_SHOWNORMAL, WM_APP,
            },
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    changelog::{self, Version},
    chrome::{self, Language},
};

/// Posted to the main window when a check ends. `wparam` is 1 for a manual check,
/// `lparam` holds the packed newer version, `UP_TO_DATE`, or `FAILED`.
pub const WM_UPDATE_CHECKED: u32 = WM_APP + 2;
const UP_TO_DATE: isize = 0;
const FAILED: isize = -1;
const SKIPPED_FILE: &str = "skipped-version";
const RELEASES: &str = "https://github.com/BilyHakim/hubbypdf/releases/tag/";

/// Checks in the background so a slow or missing network never blocks the window.
pub fn check(hwnd: HWND, manual: bool) {
    let window = hwnd.0 as usize;
    std::thread::spawn(move || {
        let result = match latest() {
            Ok(Some(version)) if newer(version, changelog::CURRENT) => pack(version),
            Ok(_) => UP_TO_DATE,
            Err(_) => FAILED,
        };
        unsafe {
            let _ = PostMessageW(
                HWND(window as *mut c_void),
                WM_UPDATE_CHECKED,
                WPARAM(manual.into()),
                LPARAM(result),
            );
        }
    });
}

/// Tells the user about the result. Automatic checks stay silent unless there is a newer
/// version that the user has not already declined.
pub fn report(hwnd: HWND, language: Language, manual: bool, result: isize) {
    let show = |text: &str, style| {
        let text = wide(text);
        unsafe { MessageBoxW(hwnd, PCWSTR(text.as_ptr()), w!("HubbyPDF"), style) }
    };
    if result == UP_TO_DATE || result == FAILED {
        if !manual {
            return;
        }
        if result == UP_TO_DATE {
            let text = language.text(("HubbyPDF sudah versi terbaru.", "HubbyPDF is up to date."));
            show(
                &format!("{text} ({})", changelog::CURRENT),
                MB_OK | MB_ICONINFORMATION,
            );
        } else {
            let text = language.text((
                "Tidak bisa mengecek update. Periksa koneksi internet lalu coba lagi.",
                "Could not check for updates. Check your internet connection and try again.",
            ));
            show(text, MB_OK | MB_ICONWARNING);
        }
        return;
    }

    let version = unpack(result);
    if !manual && skipped().as_deref() == Some(version.as_str()) {
        return;
    }
    let question = match language {
        Language::Indonesian => format!(
            "HubbyPDF {version} sudah tersedia. Anda memakai versi {}.\n\nBuka halaman unduhan?",
            changelog::CURRENT
        ),
        Language::English => format!(
            "HubbyPDF {version} is available. You have version {}.\n\nOpen the download page?",
            changelog::CURRENT
        ),
    };
    // An automatic popup can appear while the user is typing, so Enter must not accept it.
    let default = if manual {
        Default::default()
    } else {
        MB_DEFBUTTON2
    };
    if show(&question, MB_YESNO | MB_ICONINFORMATION | default) == IDYES {
        let url = wide(&format!("{RELEASES}v{version}"));
        unsafe {
            ShellExecuteW(
                hwnd,
                w!("open"),
                PCWSTR(url.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    } else {
        let _ = chrome::save_preference(SKIPPED_FILE, &version);
    }
}

fn skipped() -> Option<String> {
    let file = chrome::preference_file(SKIPPED_FILE)?;
    Some(std::fs::read_to_string(file).ok()?.trim().to_owned())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn newer(version: Version, current: &str) -> bool {
    changelog::parse_version(current).is_some_and(|current| version > current)
}

fn pack((major, minor, patch): Version) -> isize {
    ((major.min(0x7fff) as isize) << 32)
        | ((minor.min(0xffff) as isize) << 16)
        | patch.min(0xffff) as isize
}

fn unpack(value: isize) -> String {
    format!(
        "{}.{}.{}",
        value >> 32,
        (value >> 16) & 0xffff,
        value & 0xffff
    )
}

/// Reads `"tag_name": "v1.2.3"` from the GitHub API response.
fn tag_version(json: &str) -> Option<Version> {
    let rest = json.split_once("\"tag_name\"")?.1;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let tag = rest.strip_prefix('"')?.split_once('"')?.0;
    changelog::parse_version(tag.strip_prefix('v').unwrap_or(tag))
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> windows::core::Result<Self> {
        if raw.is_null() {
            Err(windows::core::Error::from_win32())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// The newest published release, or `None` when the repository has none yet.
fn latest() -> Result<Option<Version>, Box<dyn std::error::Error>> {
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("HubbyPDF"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000)?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            w!("api.github.com"),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            w!("/repos/BilyHakim/hubbypdf/releases/latest"),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, ptr::null_mut())?;

        let mut status = 0_u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            ptr::null_mut(),
        )?;
        match status {
            200 => {}
            404 => return Ok(None),
            _ => return Err(format!("HTTP {status}").into()),
        }

        let mut body = Vec::new();
        let mut chunk = [0_u8; 8192];
        loop {
            let mut read = 0_u32;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > 1 << 20 {
                return Err("response too large".into());
            }
        }
        tag_version(&String::from_utf8_lossy(&body))
            .map(Some)
            .ok_or_else(|| "unrecognised release tag".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_release_tag() {
        let json = r#"{"url":"x","tag_name": "v0.2.10","name":"n"}"#;
        assert_eq!(tag_version(json), Some((0, 2, 10)));
        assert_eq!(tag_version(r#"{"message":"Not Found"}"#), None);
        assert_eq!(tag_version(r#"{"tag_name":"nightly"}"#), None);
    }

    #[test]
    fn only_a_higher_version_counts() {
        assert!(newer((0, 1, 10), "0.1.9"));
        assert!(!newer((0, 1, 9), "0.1.9"));
        assert!(!newer((0, 1, 8), "0.1.9"));
        assert_eq!(unpack(pack((1, 20, 300))), "1.20.300");
    }

    #[test]
    #[ignore = "needs the network"]
    fn reaches_github() {
        latest().unwrap();
    }
}
