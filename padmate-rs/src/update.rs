//! Prompt-only update check against the project's latest GitHub release.
//!
//! The lite runtime never downloads or installs anything itself. It asks the
//! GitHub API for the latest published release, compares its tag with this
//! binary's version, and leaves the actual download to the user's browser.

use serde_json::Value;

pub const RELEASES_PAGE: &str = "https://github.com/MizupiG/padmate-lite/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub latest: String,
    pub available: bool,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn version_numbers(version: &str) -> Vec<u64> {
    let trimmed = version
        .trim()
        .trim_start_matches(|c| c == 'v' || c == 'V');
    let numeric = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    numeric
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect()
}

/// Numeric part comparison, enough for the project's `vMAJOR.MINOR.PATCH`
/// release tags. A prerelease suffix is ignored because `releases/latest`
/// never points at a prerelease or draft.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let candidate = version_numbers(candidate);
    let current = version_numbers(current);
    let length = candidate.len().max(current.len());
    for index in 0..length {
        let left = candidate.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

/// Parse the response of `GET /repos/.../releases/latest`. Only the tag and
/// the published state are trusted; the download page is always the
/// project's fixed releases URL.
pub fn parse_release(body: &str) -> Result<CheckResult, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|_| "invalid GitHub response".to_string())?;
    if value
        .get("draft")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || value
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return Err("latest release is not published".to_string());
    }
    let tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "release has no tag".to_string())?;
    let latest = tag
        .trim_start_matches(|c| c == 'v' || c == 'V')
        .to_string();
    let available = is_newer(&latest, current_version());
    Ok(CheckResult { latest, available })
}

#[cfg(windows)]
mod http {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn get_latest_release() -> Result<String, String> {
        unsafe {
            let agent = wide(&format!("padmate-lite/{}", env!("CARGO_PKG_VERSION")));
            let session = Handle(WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ));
            if session.0.is_null() {
                return Err("could not open WinHTTP".to_string());
            }
            let _ = WinHttpSetTimeouts(session.0, 4_000, 4_000, 5_000, 8_000);

            let host = wide("api.github.com");
            let connection = Handle(WinHttpConnect(session.0, host.as_ptr(), 443, 0));
            if connection.0.is_null() {
                return Err("could not connect to GitHub".to_string());
            }

            let verb = wide("GET");
            let path = wide("/repos/MizupiG/padmate-lite/releases/latest");
            let request = Handle(WinHttpOpenRequest(
                connection.0,
                verb.as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ));
            if request.0.is_null() {
                return Err("could not create the update request".to_string());
            }

            let headers = wide(
                "Accept: application/vnd.github+json\r\nUser-Agent: padmate-lite\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
            );
            let sent = WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                headers.len() as u32 - 1,
                null(),
                0,
                0,
                0,
            );
            if sent == 0 {
                return Err("could not send the update request".to_string());
            }

            if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
                return Err("no response from GitHub".to_string());
            }

            let mut status: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            let got_status = WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                &mut status as *mut u32 as *mut c_void,
                &mut status_len,
                null_mut(),
            );
            if got_status == 0 || status != 200 {
                return Err(format!("GitHub returned HTTP {status}"));
            }

            let mut body = Vec::new();
            loop {
                let mut available: u32 = 0;
                if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                    return Err("could not read the GitHub response".to_string());
                }
                if available == 0 {
                    break;
                }
                let mut chunk = vec![0u8; available.min(65_536) as usize];
                let mut read: u32 = 0;
                if WinHttpReadData(
                    request.0,
                    chunk.as_mut_ptr() as *mut c_void,
                    chunk.len() as u32,
                    &mut read,
                ) == 0
                    || read == 0
                {
                    return Err("could not read the GitHub response".to_string());
                }
                chunk.truncate(read as usize);
                body.extend_from_slice(&chunk);
                if body.len() > 512 * 1024 {
                    return Err("GitHub response was unexpectedly large".to_string());
                }
            }

            String::from_utf8(body).map_err(|_| "GitHub response was not UTF-8".to_string())
        }
    }
}

/// Ask GitHub for the latest stable release and decide whether it is newer
/// than this binary. Network failures are returned as plain errors; callers
/// decide whether to show them (a manual check) or ignore them (the automatic
/// check at startup).
pub fn check_latest() -> Result<CheckResult, String> {
    #[cfg(windows)]
    {
        let body = http::get_latest_release()?;
        parse_release(&body)
    }
    #[cfg(not(windows))]
    {
        Err("update checks are only available on Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_release_comparison_is_numeric() {
        assert!(is_newer("v0.2.7", "0.2.6"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("v0.2.6", "0.2.6"));
        assert!(!is_newer("0.2.5", "0.2.6"));
        assert!(!is_newer("", "0.2.6"));
    }

    #[test]
    fn parses_a_github_release() {
        let body = r#"{"tag_name":"v9.9.9","html_url":"https://github.com/MizupiG/padmate-lite/releases/tag/v9.9.9","draft":false,"prerelease":false}"#;
        let result = parse_release(body).unwrap();
        assert_eq!(result.latest, "9.9.9");
        assert!(result.available);
    }

    #[test]
    fn rejects_unpublished_or_malformed_releases() {
        assert!(parse_release(r#"{"tag_name":"v1.0.0","draft":true}"#).is_err());
        assert!(parse_release(r#"{"tag_name":"v1.0.0","prerelease":true}"#).is_err());
        assert!(parse_release(r#"{"message":"API rate limit exceeded"}"#).is_err());
        assert!(parse_release("not json").is_err());
    }
}
