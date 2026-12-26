//! GitHub Releases auto-updater for OpenWalkman (PC Windows via native WinHTTP,
//! Android via native HttpsURLConnection + WmApkProvider). Zero extra crates.

use serde_json::Value;
use std::sync::mpsc::Sender;

pub const APP_VERSION: &str = "1.6.4e";
#[allow(dead_code)]
pub const GITHUB_REPO: &str = "ExelecAKL/OpenWalkman";
pub const LATEST_API_URL: &str =
    "https://api.github.com/repos/ExelecAKL/OpenWalkman/releases/latest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub notes: String,
    pub asset_name: String,
    pub download_url: String,
    pub asset_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading { downloaded: u64, total: u64 },
    Installing,
    Failed(String),
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum DownloadProgress {
    Bytes { downloaded: u64, total: u64 },
    ReadyToInstall(std::path::PathBuf),
    AndroidInstallerLaunched,
    Error(String),
}

pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32, u8)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch_raw = parts.next().unwrap_or("0");
    if parts.next().is_some() {
        return None;
    }
    let digit_end = patch_raw
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(patch_raw.len());
    let patch = patch_raw[..digit_end].parse::<u32>().ok()?;
    let tail = &patch_raw[digit_end..];
    let hotfix = match tail.as_bytes() {
        [] => 0u8,
        [b] if b.is_ascii_alphabetic() => (b.to_ascii_lowercase() - b'a') + 1,
        _ => return None,
    };
    Some((major, minor, patch, hotfix))
}

pub fn is_newer(remote_tag: &str, current_version: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current_version)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn parse_release_json(body: &str, current_version: &str, for_android: bool) -> Result<Option<ReleaseInfo>, String> {
    let json: Value = serde_json::from_str(body).map_err(|e| format!("Invalid release response: {e}"))?;
    if json["draft"] == true || json["prerelease"] == true {
        return Ok(None);
    }
    let tag = json["tag_name"]
        .as_str()
        .ok_or_else(|| "Release missing tag_name".to_owned())?
        .trim()
        .to_owned();
    if !is_newer(&tag, current_version) {
        return Ok(None);
    }
    let assets = json["assets"].as_array().cloned().unwrap_or_default();
    let picked = select_platform_asset(&assets, for_android)
        .ok_or_else(|| "No compatible installer asset found in latest release.".to_owned())?;

    let raw_notes = json["body"].as_str().unwrap_or("").trim();
    let notes = summarize_notes(raw_notes);
    Ok(Some(ReleaseInfo {
        tag,
        notes,
        asset_name: picked.0,
        download_url: picked.1,
        asset_size: picked.2,
    }))
}

fn select_platform_asset(assets: &[Value], for_android: bool) -> Option<(String, String, u64)> {
    let mut candidates: Vec<(u8, String, String, u64)> = Vec::new();
    for asset in assets {
        let Some(name) = asset["name"].as_str() else { continue };
        let Some(url) = asset["browser_download_url"].as_str() else { continue };
        let size = asset["size"].as_u64().unwrap_or(0);
        let lower = name.to_ascii_lowercase();
        let prio = if for_android {
            if lower.ends_with(".apk") && lower.contains("arm64") {
                Some(0)
            } else if lower.ends_with(".apk") {
                Some(1)
            } else {
                None
            }
        } else if lower.ends_with("-setup.exe") || lower.ends_with("setup.exe") {
            Some(0)
        } else if lower.ends_with(".msi") {
            Some(1)
        } else {
            None
        };
        if let Some(p) = prio {
            candidates.push((p, name.to_owned(), url.to_owned(), size));
        }
    }
    candidates.sort_by_key(|c| c.0);
    candidates.into_iter().next().map(|(_, n, u, s)| (n, u, s))
}

fn summarize_notes(raw: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut chars = 0usize;
    let mut prev_blank = true;
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            if !prev_blank && !lines.is_empty() {
                lines.push(String::new());
                prev_blank = true;
            }
            continue;
        }
        if trimmed.starts_with("![")
            || trimmed.starts_with('|')
            || trimmed.starts_with("---")
            || trimmed.starts_with("***")
            || trimmed.starts_with("```")
            || trimmed.starts_with("<img")
            || trimmed.starts_with("<div")
            || trimmed.starts_with("</div")
        {
            continue;
        }
        let is_heading = trimmed.starts_with('#');
        let is_bullet = trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("• ");
        let body = trimmed
            .trim_start_matches('#')
            .trim_start_matches(['-', '*', '•'])
            .replace("**", "")
            .replace("__", "")
            .replace('`', "")
            .trim()
            .to_owned();
        if body.is_empty() {
            continue;
        }
        let formatted = if is_heading {
            if !prev_blank && !lines.is_empty() {
                lines.push(String::new());
            }
            body
        } else if is_bullet {
            format!("• {body}")
        } else {
            body
        };
        chars += formatted.len() + 1;
        lines.push(formatted);
        prev_blank = false;
        if lines.len() >= 64 || chars >= 3200 {
            break;
        }
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        "New Walkman improvements, fixes, and audio refinements.".into()
    } else {
        lines.join("\n")
    }
}

pub fn check_latest_release() -> Result<Option<ReleaseInfo>, String> {
    #[cfg(windows)]
    {
        let body = win_https_get_text(LATEST_API_URL)?;
        parse_release_json(&body, APP_VERSION, false)
    }
    #[cfg(target_os = "android")]
    {
        let body = crate::android_bt::https_get_text(LATEST_API_URL)?;
        parse_release_json(&body, APP_VERSION, true)
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        Ok(None)
    }
}

pub fn download_and_launch(info: ReleaseInfo, tx: Sender<DownloadProgress>) {
    #[cfg(windows)]
    {
        if let Err(err) = win_download_and_launch(&info, &tx) {
            let _ = tx.send(DownloadProgress::Error(err));
        }
    }
    #[cfg(target_os = "android")]
    {
        if let Err(err) = crate::android_bt::download_and_install_apk(&info.download_url, info.asset_size, &tx) {
            let _ = tx.send(DownloadProgress::Error(err));
        }
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = info;
        let _ = tx.send(DownloadProgress::Error(
            "Automatic updates are available on Windows and Android.".into(),
        ));
    }
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
struct WinHttpHandle(*mut core::ffi::c_void);
#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = windows::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[derive(Debug)]
pub enum HttpBytesResult {
    Ok(Vec<u8>),
    HttpStatus(u16),
    NetworkError(#[allow(dead_code)] String),
}

#[cfg(windows)]
fn win_http_open_request_status(
    url: &str,
    accept: &str,
) -> Result<(WinHttpHandle, WinHttpHandle, WinHttpHandle, u32, u64), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::*;

    let wide_url: Vec<u16> = url.encode_utf16().collect();
    let mut host = vec![0u16; 256];
    let mut path = vec![0u16; 2048];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host.as_mut_ptr()),
        dwHostNameLength: host.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path.as_mut_ptr()),
        dwUrlPathLength: path.len() as u32,
        ..Default::default()
    };
    unsafe {
        WinHttpCrackUrl(&wide_url, 0, &mut comps)
            .map_err(|e| format!("Invalid update URL: {e}"))?;
    }
    let host_w = to_wide(&String::from_utf16_lossy(&host[..comps.dwHostNameLength as usize]));
    let path_w = to_wide(&String::from_utf16_lossy(&path[..comps.dwUrlPathLength as usize]));
    let ua_w = to_wide(&format!("OpenWalkman/{APP_VERSION}"));
    let verb_w = to_wide("GET");

    let session = unsafe {
        WinHttpOpen(
            PCWSTR(ua_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session.is_null() {
        return Err("Unable to initialize Windows HTTPS session.".into());
    }
    let session = WinHttpHandle(session);

    let connect = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), comps.nPort, 0) };
    if connect.is_null() {
        return Err("Could not reach remote host.".into());
    }
    let connect = WinHttpHandle(connect);

    let flags = if comps.nScheme == WINHTTP_INTERNET_SCHEME(2) || url.starts_with("https://") {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let req = unsafe {
        WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    };
    if req.is_null() {
        return Err("Failed to prepare HTTPS request.".into());
    }
    let req = WinHttpHandle(req);

    // Follow CDN redirects cleanly
    let redir: u32 = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
    unsafe {
        let _ = WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redir.to_le_bytes()),
        );
        let _ = WinHttpSetTimeouts(req.0, 5000, 6000, 6000, 10000);
    }

    let headers: Vec<u16> = format!("Accept: {accept}\r\n").encode_utf16().collect();
    unsafe {
        WinHttpSendRequest(req.0, Some(&headers), None, 0, 0, 0)
            .map_err(|_| "Could not connect to server. Check your internet connection.".to_owned())?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .map_err(|_| "No response received from server.".to_owned())?;
    }

    let mut status_code: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    unsafe {
        let _ = WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        );
    }

    let mut cl_buf = [0u16; 64];
    let mut cl_len = (cl_buf.len() * 2) as u32;
    let content_len = unsafe {
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            PCWSTR::null(),
            Some(cl_buf.as_mut_ptr().cast()),
            &mut cl_len,
            std::ptr::null_mut(),
        )
        .is_ok()
        {
            String::from_utf16_lossy(&cl_buf[..(cl_len as usize / 2)])
                .trim()
                .parse::<u64>()
                .unwrap_or(0)
        } else {
            0
        }
    };
    Ok((session, connect, req, status_code, content_len))
}

#[cfg(windows)]
fn win_http_open_request(
    url: &str,
    accept: &str,
) -> Result<(WinHttpHandle, WinHttpHandle, WinHttpHandle, u64), String> {
    let (s, c, req, code, cl) = win_http_open_request_status(url, accept)?;
    if !(200..300).contains(&code) {
        return Err(format!("GitHub Releases returned HTTP {code}."));
    }
    Ok((s, c, req, cl))
}

/// Reusable zero-crate native HTTPS binary GET with explicit HTTP status reporting.
pub fn https_get_bytes_status(url: &str, accept: &str, max_bytes: usize) -> HttpBytesResult {
    #[cfg(windows)]
    {
        win_https_get_bytes_status(url, accept, max_bytes)
    }
    #[cfg(target_os = "android")]
    {
        match crate::android_bt::https_get_bytes_with_status(url, accept, max_bytes) {
            Ok((code, body)) if (200..300).contains(&code) => HttpBytesResult::Ok(body),
            Ok((code, _)) => HttpBytesResult::HttpStatus(code),
            Err(e) => HttpBytesResult::NetworkError(e),
        }
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = (url, accept, max_bytes);
        HttpBytesResult::NetworkError("HTTPS fetch unavailable on this target".into())
    }
}

#[cfg(windows)]
fn win_https_get_bytes_status(url: &str, accept: &str, max_bytes: usize) -> HttpBytesResult {
    use windows::Win32::Networking::WinHttp::WinHttpReadData;
    let (_s, _c, req, code, _) = match win_http_open_request_status(url, accept) {
        Ok(v) => v,
        Err(e) => return HttpBytesResult::NetworkError(e),
    };
    if !(200..300).contains(&code) {
        return HttpBytesResult::HttpStatus(code as u16);
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 16384];
    loop {
        let mut read = 0u32;
        if let Err(e) = unsafe {
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read)
        } {
            return HttpBytesResult::NetworkError(format!("Failed reading HTTPS body: {e}"));
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
        if out.len() > max_bytes {
            return HttpBytesResult::NetworkError("HTTPS response exceeded size cap".into());
        }
    }
    HttpBytesResult::Ok(out)
}

#[cfg(windows)]
fn win_https_get_text(url: &str) -> Result<String, String> {
    use windows::Win32::Networking::WinHttp::WinHttpReadData;
    let (_s, _c, req, _) = win_http_open_request(url, "application/vnd.github+json")?;
    let mut out = Vec::new();
    let mut buf = [0u8; 16384];
    loop {
        let mut read = 0u32;
        unsafe {
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read)
                .map_err(|e| format!("Failed reading GitHub response: {e}"))?;
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
        if out.len() > 2 * 1024 * 1024 {
            break;
        }
    }
    String::from_utf8(out).map_err(|e| format!("Invalid UTF-8 response: {e}"))
}

#[cfg(windows)]
fn win_download_and_launch(
    info: &ReleaseInfo,
    tx: &Sender<DownloadProgress>,
) -> Result<(), String> {
    use std::io::Write;
    use windows::Win32::Networking::WinHttp::WinHttpReadData;

    let (_s, _c, req, header_total) = win_http_open_request(&info.download_url, "application/octet-stream")?;
    let total = if header_total > 0 { header_total } else { info.asset_size };
    let file_name = if info.asset_name.to_ascii_lowercase().ends_with(".msi") {
        format!("Walkman-Update-{}.msi", info.tag)
    } else {
        format!("Walkman-Update-{}-Setup.exe", info.tag)
    };
    let dest = std::env::temp_dir().join(file_name);
    let mut file = std::fs::File::create(&dest)
        .map_err(|e| format!("Could not create temp installer file: {e}"))?;
    let mut buf = [0u8; 32768];
    let mut downloaded = 0u64;
    let mut last_emit = 0u64;
    loop {
        let mut read = 0u32;
        unsafe {
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read)
                .map_err(|e| format!("Download interrupted: {e}"))?;
        }
        if read == 0 {
            break;
        }
        file.write_all(&buf[..read as usize])
            .map_err(|e| format!("Disk write error: {e}"))?;
        downloaded += read as u64;
        if downloaded - last_emit >= 131_072 || (total > 0 && downloaded >= total) {
            last_emit = downloaded;
            let _ = tx.send(DownloadProgress::Bytes { downloaded, total });
        }
    }
    file.flush().map_err(|e| format!("Flush failed: {e}"))?;
    drop(file);
    if downloaded < 16_384 {
        return Err("Downloaded update package was incomplete.".into());
    }
    let _ = tx.send(DownloadProgress::Bytes {
        downloaded,
        total: total.max(downloaded),
    });

    // Automatically launch stylized Walkman-Setup.exe with --auto (or msiexec /qb for .msi)
    let launch_res = if dest
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("msi"))
    {
        std::process::Command::new("msiexec.exe")
            .args(["/i", dest.to_str().unwrap_or(""), "/qb"])
            .spawn()
    } else {
        std::process::Command::new(&dest).arg("--auto").spawn()
    };
    launch_res.map_err(|e| format!("Could not launch Walkman updater: {e}"))?;
    let _ = tx.send(DownloadProgress::ReadyToInstall(dest));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_compares_correctly() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("v1.2.0", "1.0.9"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(is_newer("v1.5.2b", "1.5.2"));
        assert!(is_newer("v1.5.2c", "1.5.2b"));
        assert!(is_newer("v1.5.3", "1.5.2b"));
        assert!(!is_newer("v1.5.2b", "1.5.2b"));
        assert!(!is_newer("v1.5.2", "1.5.2b"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("v0.9.9", "1.0.0"));
        assert_eq!(parse_semver("v1.5.2bb"), None);
    }

    #[test]
    fn release_json_picks_platform_assets() {
        let sample = r###"{
            "tag_name": "v1.2.0",
            "draft": false,
            "prerelease": false,
            "body": "## Highlights\n- Modern cassette deck\n- Faster gapless handoff",
            "assets": [
                {"name": "Walkman-Windows-x64.msi", "size": 130000000, "browser_download_url": "https://example.com/w.msi"},
                {"name": "Walkman-Setup.exe", "size": 135000000, "browser_download_url": "https://example.com/setup.exe"},
                {"name": "Walkman-Android-arm64.apk", "size": 17000000, "browser_download_url": "https://example.com/w.apk"}
            ]
        }"###;
        let pc = parse_release_json(sample, "1.0.0", false).unwrap().unwrap();
        assert_eq!(pc.asset_name, "Walkman-Setup.exe");
        assert_eq!(pc.tag, "v1.2.0");
        assert!(pc.notes.contains("Modern cassette deck"));

        let android = parse_release_json(sample, "1.0.0", true).unwrap().unwrap();
        assert_eq!(android.asset_name, "Walkman-Android-arm64.apk");

        assert!(parse_release_json(sample, "1.2.0", false).unwrap().is_none());
    }

    #[test]
    fn release_notes_preserve_full_scrollable_bullets() {
        let body = "## What's New\n- Fix 1\n- Fix 2\n- Fix 3\n- Fix 4\n- Fix 5\n- Fix 6\n\n## Audio\n- DSD Native\n- **MP3** recovery";
        let notes = summarize_notes(body);
        assert!(notes.contains("What's New"));
        assert!(notes.contains("• Fix 1"));
        assert!(notes.contains("• Fix 6"));
        assert!(notes.contains("• MP3 recovery"));
    }
}
